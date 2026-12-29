package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.io.File;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * The target for Android's Share. It waits for the saved session, then opens the same chat list as Forward.
 * Nothing is sent until the person presses Send for a chat, whatever the other app asks for. With app lock on,
 * no chat is read or listed until the phone's check passed.
 */
public final class ShareActivity extends Activity {
    private static final long POLL_MS = 300, START_GRACE_MS = 5_000, START_TIMEOUT_MS = 30_000;

    /** The share before this one. Nothing leads back to it, so the next one closes it. */
    private static java.lang.ref.WeakReference<ShareActivity> last = new java.lang.ref.WeakReference<>(null);

    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final Runnable poll = this::poll;
    private TextView line;
    /** Up while a large file is copied, to give it up. */
    private Button cancel;
    private WebChatTools tools;
    private List<Uri> shared;
    private CharSequence words;
    private long started;
    /** The list was closed, but what was pressed in it may still be on its way. */
    private boolean leaving;
    /** What was shared is good, and the session is being waited for. */
    private boolean waiting;
    private final LockGate gate = new LockGate(this, () -> {}, this::unlocked, this::finish);

    @Override protected void attachBaseContext(android.content.Context base) {
        super.attachBaseContext(base);
        DarkMode.attach(this, base);
    }

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        ShareActivity before = last.get();
        last = new java.lang.ref.WeakReference<>(this);
        if (before != null) before.leave();
        Palette palette = Palette.forUiMode(getResources().getConfiguration().uiMode);
        int pad = Math.round(24 * getResources().getDisplayMetrics().density);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setGravity(Gravity.CENTER);
        root.setBackgroundColor(palette.background);
        root.setFitsSystemWindows(true);
        line = new TextView(this);
        line.setTextColor(palette.ink);
        line.setTextSize(16);
        line.setGravity(Gravity.CENTER);
        line.setPadding(pad, pad, pad, pad);
        root.addView(line);
        cancel = new Button(this);
        cancel.setText("Cancel");
        // Leaving disposes the tools, which stops the copy and lets go of what was copied.
        cancel.setOnClickListener(v -> finish());
        cancel.setVisibility(View.GONE);
        root.addView(cancel, new LinearLayout.LayoutParams(-2, -2));
        setContentView(root);
        Intent intent = getIntent();
        try {
            shared = files(intent);
            if (shared != null && shared.size() <= 1) words = intent.getCharSequenceExtra(Intent.EXTRA_TEXT);
        } catch (RuntimeException malformed) { shared = null; }
        if (shared == null || shared.isEmpty() && ShareInput.text(words) == null) {
            line.setText("Choose text or files to share.");
            return;
        }
        if (shared.size() > ShareInput.MAX_FILES) {
            line.setText("Share up to " + ShareInput.MAX_FILES + " files at a time.");
            return;
        }
        if (MessengerSyncState.signingOut) { finish(); return; }
        if (MessengerSyncState.get().phase == MessengerSyncState.Phase.RUNNING) { waiting = true; poll(); return; }
        // An exported activity must respect Disconnect, even when a session is still saved.
        if (!SyncRestartReceiver.wanted(this)) {
            line.setText("Open Pigeon and connect, then share again.");
            return;
        }
        line.setText("Connecting to Messenger…");
        waiting = true;
        started = SystemClock.elapsedRealtime();
        try { MessengerSyncService.start(getApplicationContext()); }
        catch (RuntimeException refused) { line.setText("The connection service could not start."); return; }
        main.post(poll);
    }

    /** What was pressed in the list still goes out: closing it is what Done does. */
    private void leave() {
        if (isFinishing() || isDestroyed() || tools != null && tools.closeForward()) return;
        finish();
    }

    private void poll() {
        if (isFinishing() || isDestroyed() || tools != null || gate.locked()) return;
        MessengerSyncState.Snapshot now = MessengerSyncState.get();
        if (MessengerSyncState.signingOut) { finish(); return; }
        switch (now.phase) {
            case NO_SESSION: case BROKEN:
                line.setText("Open Pigeon and sign in, then share again.");
                return;
            case RUNNING:
                if (now.account != null && now.handle != 0) { open(now.account); return; }
                break;
            case IDLE:
                if (SystemClock.elapsedRealtime() - started >= START_GRACE_MS) {
                    line.setText("Pigeon could not connect. Try again.");
                    return;
                }
                break;
            default: break;
        }
        if (SystemClock.elapsedRealtime() - started >= START_TIMEOUT_MS) {
            line.setText("Pigeon could not connect. Try again.");
            return;
        }
        main.postDelayed(poll, POLL_MS);
    }

    /** The wait for the session starts over, as the time behind the lock is not its fault. */
    private void unlocked() {
        if (!waiting || tools != null) return;
        main.removeCallbacks(poll);
        started = SystemClock.elapsedRealtime();
        poll();
    }

    @Override protected void onStart() {
        super.onStart();
        gate.start();
    }

    @Override protected void onResume() {
        super.onResume();
        gate.resume();
    }

    @Override protected void onStop() {
        gate.stop();
        super.onStop();
    }

    @SuppressWarnings("deprecation")
    @Override public void startActivityForResult(Intent intent, int request, Bundle options) {
        super.startActivityForResult(intent, request, options);
        gate.errand();
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        gate.result(request, result);
    }

    /** Null means invalid. Never turn a malformed file share into a text send. */
    @SuppressWarnings("deprecation")
    static List<Uri> files(Intent intent) {
        List<Uri> files = new ArrayList<>();
        try {
            boolean multiple = Intent.ACTION_SEND_MULTIPLE.equals(intent.getAction());
            if (!multiple && !Intent.ACTION_SEND.equals(intent.getAction())) return null;
            if (intent.hasExtra(Intent.EXTRA_STREAM)) {
                if (multiple) {
                    List<?> several = intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
                    if (several == null || several.isEmpty()) return null;
                    for (Object file : several) {
                        if (!(file instanceof Uri)) return null;
                        files.add((Uri) file);
                        if (files.size() > ShareInput.MAX_FILES) break;
                    }
                } else {
                    Uri file = intent.getParcelableExtra(Intent.EXTRA_STREAM);
                    if (file == null) return null;
                    files.add(file);
                }
            } else if (intent.getClipData() != null) {
                android.content.ClipData clip = intent.getClipData();
                for (int i = 0; i < clip.getItemCount(); i++) {
                    Uri uri = clip.getItemAt(i).getUri();
                    if (uri == null && multiple) return null;
                    if (uri != null) files.add(uri);
                    if (files.size() > ShareInput.MAX_FILES) break;
                }
            }
            if (multiple && files.isEmpty() || !multiple && files.size() > 1) return null;
        } catch (RuntimeException malformed) { return null; }
        return files;
    }

    private void open(String account) {
        NativeSendSetting.Store settings = NativeSendSetting.of(
                getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE));
        if (!NativeSendSetting.allowed(settings, account)) {
            line.setText("Sending is off. Open Pigeon, tap Settings, turn on Allow sending, then share again.");
            return;
        }
        File inbox = new File(getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite");
        tools = new WebChatTools(this, account, () -> new NativeSessionSender(settings, account, inbox, worker,
                task -> main.post(task), new NativeSendFlow.Tracking()));
        String thread = null;
        try { thread = ShortcutSync.thread(getIntent().getStringExtra(Intent.EXTRA_SHORTCUT_ID), account); }
        catch (RuntimeException malformed) { /* No chat is chosen. */ }
        if (thread == null) { offer(); return; }
        line.setText("Opening chats…");
        final String chosen = thread, path = inbox.getAbsolutePath();
        final WebChatTools opening = tools;
        worker.execute(() -> {
            NativeInbox.Message row = chosen(path, account, chosen);
            main.post(() -> {
                if (tools != opening || isFinishing() || isDestroyed()) return;
                opening.shareTo(row);
                offer();
            });
        });
    }

    /** The picked chat as a list row, or null unless this account can send to it now. */
    private static NativeInbox.Message chosen(String path, String account, String thread) {
        try {
            if (!ChatShortcuts.writable(path, account, thread)) return null;
            ChatManageFlow.Chat chat = ChatManageFlow.Chat.parse(NativeChatManager.infoNative(path, account, thread));
            if (chat == null) return null;
            return new NativeInbox.Message(thread, thread, "", "", 0, null, NativeInbox.Activity.EMPTY,
                    chat.shownName(), chat.encrypted, -1);
        } catch (RuntimeException | LinkageError unreadable) {
            return null;
        }
    }

    private void offer() {
        line.setText(shared.size() > 1 ? "Opening files…" : "");
        tools.preparing(far -> {
            if (far != null) line.setText(far);
            cancel.setVisibility(far == null ? View.GONE : View.VISIBLE);
        });
        String problem = tools.share(words, shared, getIntent().getType(),
                failure -> { if (failure == null) { leaving = true; finish(); } else line.setText(failure); },
                this::release);
        if (problem != null) line.setText(problem);
    }

    private void release() {
        WebChatTools closing = tools;
        tools = null;
        worker.shutdown();
        // Disposing ends an open list, which calls this again.
        if (closing != null) closing.dispose();
    }

    @Override protected void onPause() {
        if (tools != null) tools.pause();
        super.onPause();
    }

    @Override protected void onDestroy() {
        main.removeCallbacks(poll);
        gate.destroy();
        // After the list was closed, its last send releases everything.
        if (!leaving) release();
        super.onDestroy();
    }
}
