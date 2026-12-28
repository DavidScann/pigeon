package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.io.File;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * One chat in an Android bubble. Private: only the bubble on that chat's notification opens it, and the chat and
 * account come from the address the notification gave it, never from an extra. It is the app's own chat screen
 * held to that one chat, with the same account check, drafts, sending switch, sending path and app lock, over the
 * one session the service owns. It takes no notification down: the bubble lives on it.
 */
public final class BubbleActivity extends Activity {
    private static final long POLL_MS = 1000;
    /**
     * Android destroys a collapsed bubble's screen, so what each chat's bubble sent is followed here: a send that
     * fails afterwards returns its text the next time. Memory only. Main thread.
     */
    private static final Map<String, NativeSendFlow.Tracking> SENDS = new HashMap<>();

    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final MessengerSyncState.Screen seen = new MessengerSyncState.Screen(true);
    private final InboxFollow follow = new InboxFollow();
    private final LockGate gate = new LockGate(this, this::hideChat, this::showChat, () -> moveTaskToBack(true));
    private final Runnable poll = this::poll;
    private final Runnable news = this::news;
    private Palette palette;
    private TextView line;
    private NativeInboxView view;
    private WebChatTools tools;
    private NativeInboxController controller;
    private NativeInboxController.SavedState retained;
    /** The chat of this bubble, checked against the signed-in account; null until it has been. */
    private String account, thread, path;
    private boolean checking, over;

    /** Sign-out: no typed text of the account stays. */
    static void forget() { SENDS.clear(); }

    @Override protected void attachBaseContext(android.content.Context base) {
        super.attachBaseContext(base);
        DarkMode.attach(this, base);
    }

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        palette = Palette.forUiMode(getResources().getConfiguration().uiMode);
        line = ScreenParts.text(this, "Opening chat…", 16, palette.ink);
        line.setGravity(android.view.Gravity.CENTER);
        FullScreen.paint(this, line, palette);
        line.setFitsSystemWindows(true);
        setContentView(line);
        MessengerSyncState.Snapshot now = MessengerSyncState.get();
        if (now.phase != MessengerSyncState.Phase.RUNNING) {
            if (!SyncRestartReceiver.wanted(this)) {
                end("Open Messenger and connect, then open this again.");
                return;
            }
            try { MessengerSyncService.start(getApplicationContext()); }
            catch (RuntimeException refused) { end("The connection service could not start."); return; }
        }
        MessengerSyncState.listen(news);
        main.post(poll);
    }

    /** Between onStart and onStop. Out of sight only news is looked at, unless something is being sent. */
    private boolean started;

    /** The service has news: look now. */
    private void news() {
        main.removeCallbacks(poll);
        main.post(poll);
    }

    private void poll() {
        if (isDestroyed() || over) return;
        main.removeCallbacks(poll);
        apply(MessengerSyncState.get());
        track();
        if (started || MessengerSyncState.get().sending) main.postDelayed(poll, POLL_MS);
    }

    private void apply(MessengerSyncState.Snapshot now) {
        if (over) return;
        if (MessengerSyncState.signingOut || now.phase == MessengerSyncState.Phase.NO_SESSION
                || now.phase == MessengerSyncState.Phase.BROKEN || now.rejected()
                || account != null && now.account != null && !account.equals(now.account)) {
            end("This chat is not available. Open Messenger.");
            return;
        }
        if (gate.locked()) return;
        if (view != null) {
            if (now.phase != MessengerSyncState.Phase.RUNNING || now.status == null) view.refreshSend();
            else follow.follow(now, view, path, account);
            // Back never leads to the list here, so only a chat that was left or deleted does.
            if (controller.state().screen == NativeInboxController.Screen.THREADS)
                end("This chat is not available. Open Messenger.");
        } else if (now.phase == MessengerSyncState.Phase.RUNNING && now.account != null) {
            if (thread != null) show();
            else check(now.account);
        }
    }

    /** Whether this account may show the chat in a bubble, asked of the saved inbox off the main thread. */
    private void check(String running) {
        if (checking) return;
        Uri data = getIntent().getData();
        String chat = data == null ? null : ShortcutSync.thread(data.getSchemeSpecificPart(), running);
        if (chat == null) {
            end("This chat is not available. Open Messenger.");
            return;
        }
        checking = true;
        ChatAlerts alerts = new ChatAlerts(this, running);
        String inbox = new File(getNoBackupFilesDir(), "web-inbox-" + running + ".sqlite").getAbsolutePath();
        alerts.accountMute(one -> NativeChatManager.mutedNative(inbox, running, one));
        worker.execute(() -> {
            // As for the notification's bubble: names shown, not muted, and a chat that can be written to.
            boolean may = alerts.previews() && !alerts.muted(chat) && !alerts.accountMuted(chat)
                    && ChatShortcuts.writable(inbox, running, chat);
            main.post(() -> {
                checking = false;
                if (isDestroyed() || over) return;
                if (!may) {
                    end("This chat can’t open as a bubble. Open Messenger.");
                    return;
                }
                account = running;
                thread = chat;
                path = inbox;
                apply(MessengerSyncState.get());
                track();
            });
        });
    }

    private void show() {
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        FullScreen.paint(this, root, palette);
        root.setFitsSystemWindows(true);
        NativeSendSetting.Store settings = NativeSendSetting.of(
                getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE));
        final String owner = account;
        final File inbox = new File(path);
        NativeSendFlow.Tracking sends = SENDS.computeIfAbsent(owner + ':' + thread,
                chat -> new NativeSendFlow.Tracking());
        NativeSendFlow.Sender sender = new NativeSessionSender(settings, owner, inbox, worker,
                task -> main.post(task), sends)
                .keeping(now -> LaterSends.changed(owner, now));
        controller = NativeInboxController.forReader(path, owner, new NativeWebInbox.Reader(sender), null);
        follow.from(MessengerSyncState.get());
        boolean resumed = retained != null && controller.restoreState(retained);
        retained = null;
        setContentView(root);
        tools = new WebChatTools(this, owner, () -> new NativeSessionSender(settings, owner, inbox, worker,
                task -> main.post(task), new NativeSendFlow.Tracking()));
        tools.screen = seen;
        view = new NativeInboxView(this, root, controller, getResources().getDisplayMetrics().density,
                () -> moveTaskToBack(true), tools);
        MessageExpiry.watch(this, path, owner);
        view.setExpiry(MessageExpiry.VIEW);
        view.only(thread);
        if (resumed) NativeInbox.Changes.publish(path, owner);
        else view.openAtNewest(thread);
    }

    private void detach() {
        if (view == null) return;
        view.dispose();
        view = null;
        tools = null;
        controller = null;
        if (MessengerSyncState.watching(seen)) MessengerSyncState.watch(seen, null);
        if (!isDestroyed()) setContentView(line);
    }

    private void end(String why) {
        over = true;
        MessengerSyncState.unlisten(news);
        main.removeCallbacks(poll);
        detach();
        line.setText(why);
    }

    private void hideChat() {
        if (view == null) return;
        // Also writes a draft that has not been saved yet.
        retained = view.saveState();
        detach();
    }

    private void showChat() {
        apply(MessengerSyncState.get());
        track();
    }

    private void track() {
        if (!MessengerSyncState.watching(seen)) return;
        MessengerSyncState.watch(seen, controller == null ? null : controller.state().selectedThreadId);
    }

    @Override protected void onStart() {
        super.onStart();
        started = true;
        news();
        gate.start();
    }

    @Override protected void onResume() {
        super.onResume();
        MessengerSyncState.watch(seen, null);
        gate.resume();
        MessageExpiry.resumed();
        if (view != null) {
            NativeInbox.Changes.publish(path, account);
            view.refreshTimes();
        }
        track();
    }

    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (view == null) return;
        // The draft is written as this screen is left and read again as it is come back to.
        if (focused) view.reclaimDraft();
        else view.keepDraft();
    }

    @Override protected void onPause() {
        if (view != null) view.pauseTyping();
        if (tools != null) tools.pause();
        MessengerSyncState.leave(seen);
        super.onPause();
    }

    @Override protected void onStop() {
        started = false;
        gate.stop();
        super.onStop();
    }

    @Override protected void onDestroy() {
        over = true;
        MessengerSyncState.unlisten(news);
        main.removeCallbacks(poll);
        gate.destroy();
        detach();
        MessengerSyncState.leave(seen);
        worker.shutdown();
        super.onDestroy();
    }

    @SuppressWarnings("deprecation")
    @Override public void startActivityForResult(Intent intent, int request, Bundle options) {
        super.startActivityForResult(intent, request, options);
        gate.errand();
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (!gate.result(request, result) && tools != null) tools.result(request, result, data);
    }

    @Override public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(request, permissions, results);
        if (request == WebChatTools.VOICE_REQUEST && tools != null) tools.voicePermissionResult(results);
        if (request == WebChatTools.CAMERA_REQUEST && tools != null) tools.cameraPermissionResult(results);
        if (request == RecentMedia.REQUEST && tools != null) tools.galleryPermissionResult(results);
        if (request == LocationPrompt.REQUEST && tools != null) tools.locationPermissionResult(results);
    }

    @Override public void onBackPressed() {
        if (view != null) view.back();
        else super.onBackPressed();
    }
}
