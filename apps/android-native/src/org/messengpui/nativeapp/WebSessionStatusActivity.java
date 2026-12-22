package org.messengpui.nativeapp;

import android.Manifest;
import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.provider.Settings;
import android.view.Gravity;
import android.view.View;
import android.widget.CompoundButton;
import android.widget.LinearLayout;
import android.widget.Switch;
import android.widget.TextView;
import java.io.File;
import java.util.Arrays;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONObject;

/**
 * Shows the saved Facebook web session, which {@link MessengerSyncService} owns and keeps running, and lets the person act on it.
 *
 * <p>Opening this screen starts the service if it is not running; leaving it does not stop the
 * session. The screen reads the service's content-free status from {@link MessengerSyncState}. If no
 * session is saved, this opens {@link WebSessionLoginActivity} first. The screen shows only counts and
 * states. Threads and plain-text messages go into a per-account inbox database. The per-account
 * "Allow sending (beta)" enables outgoing messages, reactions and plain read marks.
 * See {@link NativeSendBar}. A tap on a message notification opens
 * this screen on that conversation.
 */
public final class WebSessionStatusActivity extends Activity {
    /** Extra naming the conversation a message notification opens. */
    static final String EXTRA_THREAD = "thread_id";
    static final String EXTRA_CHATS = "open_chats";
    /** Set by a conversation shortcut, which can outlive the account that published it. */
    static final String EXTRA_ACCOUNT = "shortcut_account";
    private static final int SIGN_IN_REQUEST = 1, NOTIFICATION_REQUEST = 2;
    private static final long POLL_MS = 1000;
    /** How long a freshly requested service may take to report in before the screen calls it disconnected. */
    private static final long START_GRACE_MS = 4_000;
    private static final String ASKED_NOTIFICATIONS = "asked_post_notifications";
    /** How long sign-out waits for Messenger to answer the request to remove this phone. */
    private static final long E2EE_REMOVAL_MS = 15_000;

    private final Handler main = new Handler(Looper.getMainLooper());
    /** Light or dark to match the system, resolved when the screen is created; a change recreates it. */
    private Palette palette = Palette.LIGHT;
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private TextView status, detail, openInbox, enableE2ee, connect, notificationSettings, sendNote;
    private Switch allowSend, shareActivity, showPreviews;
    private boolean allowSendBound;
    private android.widget.ScrollView statusRoot;
    private String accountId;
    private boolean signInAttempted, e2eeKeyUnavailable, signedOut;
    private boolean openChatsWhenLive;
    private long requestedAt;
    // The inbox replaces this screen's content but never ends the session the service owns.
    private NativeInboxView inboxView;
    private WebChatTools chatTools;
    private NativeInboxController inboxController;
    private String inboxPath, lastSignature = "", pendingThread, announcedThread;
    private String pendingAccount;
    private NativeInboxController.SavedState retainedInbox;
    /** The media viewer as it was before a turn, until the inbox is back to show it. */
    private ViewerKept retainedViewer;
    /** The chat whose details screen was open before a rotation. */
    private String retainedDetails;
    private long lastAppearance, lastInboxHandle, lastDirectory, lastHistory;
    private boolean lastOnline;
    private NativeSendFlow.Tracking sends = new NativeSendFlow.Tracking();

    private static final class Retained {
        final String account;
        final NativeInboxController.SavedState inbox;
        final NativeSendFlow.Tracking sends;
        final ViewerKept viewer;
        final String details;
        Retained(String account, NativeInboxController.SavedState inbox, NativeSendFlow.Tracking sends,
                ViewerKept viewer, String details) {
            this.account = account;
            this.inbox = inbox;
            this.sends = sends;
            this.viewer = viewer;
            this.details = details;
        }
    }

    private final Runnable poll = new Runnable() {
        @Override public void run() {
            if (isDestroyed() || signedOut) return;
            apply(MessengerSyncState.get());
            trackOpenThread();
            main.postDelayed(this, POLL_MS);
        }
    };

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        Object retained = getLastNonConfigurationInstance();
        if (retained instanceof Retained && !MessengerSyncState.signingOut) {
            Retained previous = (Retained) retained;
            accountId = previous.account;
            retainedInbox = previous.inbox;
            sends = previous.sends;
            retainedViewer = previous.viewer;
            retainedDetails = previous.details;
        } else if (retained instanceof Retained && ((Retained) retained).viewer != null) {
            ((Retained) retained).viewer.release();
        }
        palette = Palette.forUiMode(getResources().getConfiguration().uiMode);
        float density = getResources().getDisplayMetrics().density;
        int pad = Math.round(20 * density);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(palette.background);
        root.setFitsSystemWindows(true);
        root.setPadding(pad, pad, pad, pad);
        TextView title = new TextView(this);
        title.setText("Facebook connection");
        title.setTextColor(palette.ink);
        title.setTextSize(22);
        status = new TextView(this);
        status.setTextColor(palette.ink);
        status.setTextSize(17);
        status.setPadding(0, pad, 0, pad / 2);
        detail = new TextView(this);
        detail.setTextColor(palette.muted);
        detail.setTextSize(14);
        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.VERTICAL);
        actions.setGravity(Gravity.END);
        actions.setPadding(0, pad, 0, 0);
        openInbox = action("Open inbox", this::showInbox);
        openInbox.setVisibility(View.GONE);
        actions.addView(openInbox);
        // Shown only while the device is not registered. Registration happens on this tap and nowhere else.
        enableE2ee = action("Enable encrypted chats", this::enableEncryptedChats);
        enableE2ee.setVisibility(View.GONE);
        actions.addView(enableE2ee);
        // Shown only when the service has stopped, for example after Disconnect on its notification.
        connect = action("Connect", this::reconnectService);
        connect.setVisibility(View.GONE);
        actions.addView(connect);
        notificationSettings = action("Notification settings", this::openNotificationSettings);
        notificationSettings.setVisibility(View.GONE);
        actions.addView(notificationSettings);
        actions.addView(action("Sign out", this::signOut));
        actions.addView(action("Close", this::finish));
        root.addView(title);
        root.addView(status);
        root.addView(detail);
        // Off by default for each account.
        allowSend = new Switch(this);
        allowSend.setText("Allow sending (beta)");
        allowSend.setTextColor(palette.ink);
        allowSend.setTextSize(16);
        allowSend.setPadding(0, pad / 2, 0, 0);
        allowSend.setVisibility(View.GONE);
        allowSend.setOnCheckedChangeListener((button, checked) -> { if (allowSendBound) setSending(checked); });
        sendNote = new TextView(this);
        sendNote.setTextColor(palette.muted);
        sendNote.setTextSize(13);
        sendNote.setText("Send messages, attachments up to 8 MiB and reactions in supported chats. "
                + "Opening a chat without end-to-end encryption also marks it read for others. "
                + "If Messenger doesn't confirm a send, check your phone. The app never retries automatically.");
        sendNote.setVisibility(View.GONE);
        root.addView(allowSend);
        root.addView(sendNote);
        shareActivity = new Switch(this);
        shareActivity.setText("Share typing and encrypted read receipts");
        shareActivity.setTextColor(palette.ink);
        shareActivity.setPadding(0, pad / 2, 0, pad / 2);
        shareActivity.setVisibility(View.GONE);
        shareActivity.setOnCheckedChangeListener((button, checked) -> {
            if (!allowSendBound || signedOut || accountId == null) return;
            NativeSendSetting.shareActivity(NativeSendSetting.of(getSharedPreferences(
                    MessengerSyncService.PREFERENCES, MODE_PRIVATE)), accountId, checked);
            MessengerSyncState.Snapshot current = MessengerSyncState.get();
            if (accountId.equals(current.account) && current.handle != 0)
                NativeWebSession.setActivityNative(current.handle, checked);
        });
        root.addView(shareActivity);
        showPreviews = new Switch(this);
        showPreviews.setText("Show names and text in message notifications");
        showPreviews.setTextColor(palette.ink);
        showPreviews.setPadding(0,pad / 2,0,pad / 2);
        showPreviews.setVisibility(View.GONE);
        showPreviews.setOnCheckedChangeListener((button,checked) -> {
            if (!allowSendBound || signedOut || accountId == null || MessengerSyncState.signingOut) return;
            ChatAlerts alerts = new ChatAlerts(this, accountId);
            alerts.previews(checked);
            if (!checked) MessageNotifier.hidePreviews(this);
        });
        root.addView(showPreviews);
        root.addView(actions);
        statusRoot = new android.widget.ScrollView(this);
        statusRoot.setBackgroundColor(palette.background);
        statusRoot.setFitsSystemWindows(true);
        root.setFitsSystemWindows(false);
        statusRoot.addView(root);
        setContentView(statusRoot);
        status.setText("Loading the saved session…");
        pendingThread = state == null ? getIntent().getStringExtra(EXTRA_THREAD) : null;
        pendingAccount = state == null ? getIntent().getStringExtra(EXTRA_ACCOUNT) : null;
        openChatsWhenLive = state == null ? getIntent().getBooleanExtra(EXTRA_CHATS, false)
                : state.getBoolean(EXTRA_CHATS, false);
        startService();
        main.post(poll);
    }

    @Override protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putBoolean(EXTRA_CHATS, !signedOut && (openChatsWhenLive || inboxView != null));
    }

    /** Keep the pane, scroll anchor and request tracking only through in-process recreation. */
    @Override public Object onRetainNonConfigurationInstance() {
        if (signedOut || MessengerSyncState.signingOut || accountId == null) return null;
        ViewerKept open = chatTools == null ? null : chatTools.keepViewer();
        String details = chatTools == null ? retainedDetails : chatTools.detailsThread();
        return new Retained(accountId, inboxView == null ? retainedInbox : inboxView.saveState(), sends,
                open == null ? retainedViewer : open, details);
    }

    /** A tap on a message notification while this screen is already open. */
    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        openChatsWhenLive = intent.getBooleanExtra(EXTRA_CHATS, false);
        String thread = intent.getStringExtra(EXTRA_THREAD);
        if (thread != null) { pendingThread = thread; pendingAccount = intent.getStringExtra(EXTRA_ACCOUNT); apply(MessengerSyncState.get()); }
        else if (openChatsWhenLive) {
            pendingThread = null;
            if (inboxView == null) apply(MessengerSyncState.get());
            else openChatsWhenLive = false;
        }
    }

    private TextView action(String label, Runnable click) {
        TextView view = new TextView(this);
        int pad = Math.round(12 * getResources().getDisplayMetrics().density);
        view.setText(label);
        view.setTextColor(palette.link);
        view.setTextSize(16);
        view.setPadding(pad, pad, pad, pad);
        view.setOnClickListener(v -> click.run());
        return view;
    }

    /** Starts the service, or reaches the one that runs, and asks once for permission to notify. */
    private void startService() {
        requestedAt = SystemClock.elapsedRealtime();
        connect.setVisibility(View.GONE);
        try {
            MessengerSyncService.start(getApplicationContext());
        } catch (RuntimeException e) {
            MessengerSyncState.set(MessengerSyncState.IDLE);
            status.setText("The connection service could not start.");
            return;
        }
        askForNotifications();
    }

    private void reconnectService() {
        status.setText("Connecting to Messenger…");
        startService();
    }

    // Android 13 and later need a runtime permission. Ask the first time only; the service runs either way.
    private void askForNotifications() {
        if (Build.VERSION.SDK_INT < 33 || checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) return;
        SharedPreferences preferences = getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE);
        if (preferences.getBoolean(ASKED_NOTIFICATIONS, false)) return;
        preferences.edit().putBoolean(ASKED_NOTIFICATIONS, true).apply();
        requestPermissions(new String[] { Manifest.permission.POST_NOTIFICATIONS }, NOTIFICATION_REQUEST);
    }

    @Override public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(request, permissions, results);
        // The next poll shows whether notifications are on.
        if (request == NOTIFICATION_REQUEST && !signedOut) apply(MessengerSyncState.get());
        // The microphone ask belongs to the open inbox's voice note; only it can start the recording.
        if (request == WebChatTools.VOICE_REQUEST && chatTools != null) chatTools.voicePermissionResult(results);
    }

    private void openNotificationSettings() {
        try {
            startActivity(new Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, getPackageName()));
        } catch (RuntimeException e) {
            status.setText("Notification settings could not be opened.");
        }
    }

    /** Shows what the service reports. The service does the loading, so this only reads. */
    private void apply(MessengerSyncState.Snapshot snapshot) {
        if (accountId != null && (snapshot.phase == MessengerSyncState.Phase.NO_SESSION
                || snapshot.phase == MessengerSyncState.Phase.BROKEN
                || snapshot.account != null && !accountId.equals(snapshot.account))) {
            detachInbox();
            pendingThread = null;
            retainedInbox = null;
            dropRetainedViewer();
            retainedDetails = null;
            sends = new NativeSendFlow.Tracking();
            accountId = null;
            allowSendBound = false;
            showSwitch(false);
            detail.setText("");
        }
        if (inboxView != null && (snapshot.phase != MessengerSyncState.Phase.RUNNING || snapshot.status == null))
            inboxView.refreshSend();
        switch (snapshot.phase) {
            case STARTING:
                openInbox.setVisibility(View.GONE);
                enableE2ee.setVisibility(View.GONE);
                status.setText("Loading the saved session…");
                break;
            case IDLE:
                openInbox.setVisibility(View.GONE);
                enableE2ee.setVisibility(View.GONE);
                if (SystemClock.elapsedRealtime() - requestedAt < START_GRACE_MS) {
                    status.setText("Loading the saved session…");
                } else {
                    status.setText("Disconnected. Messages are not received until you connect again.");
                    connect.setVisibility(View.VISIBLE);
                }
                break;
            case NO_SESSION:
                requestSignIn();
                break;
            case BROKEN:
                status.setText("The saved session could not be read. Sign out, then sign in again.");
                break;
            case RUNNING:
                accountId = snapshot.account;
                e2eeKeyUnavailable = snapshot.e2eeKeyUnavailable;
                connect.setVisibility(View.GONE);
                if (snapshot.status != null) {
                    if (inboxView == null) render(snapshot.status);
                    else publishIfChanged(snapshot);
                }
                openPendingThread();
                // An open viewer comes back at once, also while the session is still catching up.
                if (retainedViewer != null || retainedDetails != null) showInbox();
                break;
        }
        if (snapshot.phase != MessengerSyncState.Phase.RUNNING) dropRetainedViewer();
    }

    private void dropRetainedViewer() {
        if (retainedViewer != null) retainedViewer.release();
        retainedViewer = null;
    }

    /** Saves the choice for this account and applies it to the running session at once. */
    private void setSending(boolean on) {
        if (accountId == null || signedOut) return;
        NativeSendSetting.set(NativeSendSetting.of(getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE)), accountId, on);
        MessengerSyncState.Snapshot current = MessengerSyncState.get();
        if (accountId.equals(current.account) && current.handle != 0) NativeWebSession.setAllowSendNative(current.handle, on);
        shareActivity.setEnabled(on);
        if (!on && inboxView != null) inboxView.refreshSend();
    }

    private boolean sendingOn() {
        return NativeSendSetting.allowed(NativeSendSetting.of(getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE)), accountId);
    }

    private void showSwitch(boolean visible) {
        allowSend.setVisibility(visible ? View.VISIBLE : View.GONE);
        sendNote.setVisibility(visible ? View.VISIBLE : View.GONE);
        shareActivity.setVisibility(visible ? View.VISIBLE : View.GONE);
        showPreviews.setVisibility(visible ? View.VISIBLE : View.GONE);
        if (visible && !allowSendBound) {
            showPreviews.setChecked(new ChatAlerts(this,accountId).previews());
            allowSend.setChecked(sendingOn());
            shareActivity.setEnabled(sendingOn());
            shareActivity.setChecked(NativeSendSetting.sharesActivity(NativeSendSetting.of(
                    getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE)), accountId));
            allowSendBound = true;
        }
    }

    private void enableEncryptedChats() {
        long handle = MessengerSyncState.get().handle;
        if (handle == 0) return;
        // Hide at once so a second tap cannot be made; Rust accepts only the first request anyway.
        enableE2ee.setVisibility(View.GONE);
        if (!NativeWebSession.registerE2eeNative(handle)) status.setText("Encrypted chats could not be enabled right now.");
    }

    private void requestSignIn() {
        if (signInAttempted) { status.setText("Not signed in."); return; }
        signInAttempted = true;
        startActivityForResult(new Intent(this, WebSessionLoginActivity.class), SIGN_IN_REQUEST);
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (chatTools != null && chatTools.result(request, result, data)) return;
        if (request != SIGN_IN_REQUEST) return;
        if (result == RESULT_OK) { status.setText("Signed in. Starting…"); startService(); }
        else if (result == WebSessionLoginActivity.RESULT_STORAGE_FAILED)
            status.setText("The session could not be saved on this device. If another account is saved, sign out first.");
        else finish();
    }

    private void signOut() {
        // Take the session over from the poll loop and keep the service from reconnecting under it.
        main.removeCallbacks(poll);
        signedOut = true;
        retainedInbox = null;
        dropRetainedViewer();
        retainedDetails = null;
        sends = new NativeSendFlow.Tracking();
        MessengerSyncState.signingOut = true;
        NativeChatDrafts.signingOut();
        final long session = MessengerSyncState.get().handle;
        final Context app = getApplicationContext();
        enableE2ee.setVisibility(View.GONE);
        connect.setVisibility(View.GONE);
        openInbox.setVisibility(View.GONE);
        showSwitch(false);
        status.setText("Signing out…");
        final String account = accountId;
        final File dir = getNoBackupFilesDir();
        final NativeSessionStore store = NativeSessionStore.forWebSession(getApplicationContext());
        final NativeSessionStore keyStore = NativeSessionStore.forE2eeDeviceKey(getApplicationContext());
        worker.execute(() -> {
            // First ask the encrypted client to remove this phone from the Messenger devices. Whatever
            // happens there, the local sign-out below goes ahead.
            int removal = 0;
            if (session != 0) {
                removal = NativeWebSession.signOutE2eeNative(session, E2EE_REMOVAL_MS);
                NativeWebSession.stopNative(session);
            }
            // The session is over: end the service and take its notifications down before the account goes.
            SyncRestart.clear(SyncRestartReceiver.store(app.getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE)));
            MessengerSyncService.stop(app);
            MessageNotifier.cancelAllMessages(app);
            boolean cleared = false;
            String owner = account;
            try {
                if (owner == null) {
                    try (NativeSessionStore.Candidate candidate = store.readCandidate()) {
                        if (candidate != null) owner = candidate.accountId();
                    }
                }
                // The device state and its key go with the session. The web cookies are cleared last.
                if (owner != null) {
                    app.getSharedPreferences("chat-colors-" + owner, MODE_PRIVATE).edit().clear().apply();
                    app.getSharedPreferences("quick-emoji-" + owner, MODE_PRIVATE).edit().clear().apply();
                    String stickers = StickerRecents.preferencesName(owner);
                    if (stickers != null) app.getSharedPreferences(stickers, MODE_PRIVATE).edit().clear().apply();
                    ChatMedia.clearAvatars(app, owner);
                    SharedFileProvider.clear(app);
                    new ChatAlerts(app, owner).clear();
                    app.getSharedPreferences(EmojiPicker.storeName(owner), MODE_PRIVATE).edit().clear().apply();
                    SharedPreferences.Editor forget = app.getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE).edit()
                            .remove(MessengerSyncService.cursorKey(owner)).remove(SyncRestart.KEY);
                    // The choice to send belongs to the account that is leaving; the next one starts with sending off.
                    String sendKey = NativeSendSetting.key(owner);
                    if (sendKey != null) forget.remove(sendKey).remove(NativeSendSetting.activityKey(owner));
                    forget.apply();
                    if (!NativeChatDrafts.eraseStateFiles(dir, owner)) removal |= 16;
                    try { NativeE2eeKey.discard(keyStore, owner); } catch (NativeSessionStore.StoreException e) { removal |= 16; }
                    store.clear(owner);
                }
                cleared = true;
            } catch (NativeSessionStore.StoreException ignored) { }
            final boolean ok = cleared;
            final String removed = NativeE2eeText.removal(removal);
            MessengerSyncState.signingOut = false;
            main.post(() -> {
                if (isDestroyed()) return;
                status.setText(ok ? "Signed out on this device." : "Sign-out could not finish. Try again.");
                detail.setText(removed);
            });
        });
    }

    /** Show the saved conversations. The session keeps syncing underneath while this is open. */
    private void showInbox() {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (inboxView != null || snapshot.phase != MessengerSyncState.Phase.RUNNING || accountId == null
                || !accountId.equals(snapshot.account)
                || signedOut || isDestroyed()) return;
        openChatsWhenLive = false;
        float density = getResources().getDisplayMetrics().density;
        inboxPath = new File(getNoBackupFilesDir(), "web-inbox-" + accountId + ".sqlite").getAbsolutePath();
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(palette.background);
        root.setFitsSystemWindows(true);
        NativeSendFlow.Sender sender = new NativeSessionSender(
                NativeSendSetting.of(getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE)), accountId,
                new File(inboxPath), worker, task -> main.post(task), sends);
        NativeInboxController controller = NativeInboxController.forReader(
                inboxPath, accountId, new NativeWebInbox.Reader(sender), null);
        // The initial page already includes these writes. Only later changes require a refresh.
        lastSignature = snapshot.inboxSignature;
        lastAppearance = snapshot.appearance;
        lastDirectory = snapshot.directory;
        lastInboxHandle = snapshot.handle;
        lastHistory = snapshot.history;
        lastOnline = false;
        boolean resumed = pendingThread == null && retainedInbox != null && controller.restoreState(retainedInbox);
        retainedInbox = null;
        if (!resumed) controller.start();
        setContentView(root);
        inboxController = controller;
        final String owner = accountId, saved = inboxPath;
        chatTools = new WebChatTools(this, accountId, () -> new NativeSessionSender(
                NativeSendSetting.of(getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE)), owner,
                new File(saved), worker, task -> main.post(task), new NativeSendFlow.Tracking()));
        inboxView = new NativeInboxView(this, root, controller, density, this::closeInbox, chatTools);
        MessageExpiry.watch(this, inboxPath, accountId);
        inboxView.setExpiry(MessageExpiry.VIEW);
        if (resumed) NativeInbox.Changes.publish(inboxPath, accountId);
        String details = retainedDetails;
        retainedDetails = null;
        // Before the viewer, which was on top of it.
        if (details != null && resumed) inboxView.openDetails(details);
        ViewerKept viewer = retainedViewer;
        retainedViewer = null;
        if (viewer == null) return;
        if (resumed) chatTools.restoreViewer(viewer);
        else viewer.release();
    }

    /** Opens the conversation a notification asked for, once the session is up, and clears its notification. */
    private void openPendingThread() {
        if (pendingThread == null || signedOut) return;
        showInbox();
        if (inboxController == null) return;
        String thread = pendingThread;
        pendingThread = null;
        if (pendingAccount != null && !pendingAccount.equals(accountId)) {
            // Another account's shortcut: only the chat list.
            detachInbox();
            retainedInbox = null;
            dropRetainedViewer();
            showInbox();
            return;
        }
        chatTools.closeDetails();
        inboxController.openThread(thread);
        MessageNotifier.cancelThread(getApplicationContext(), thread);
    }

    // Reading a conversation clears its notification, and its new messages stop notifying while it is open.
    private void trackOpenThread() {
        // Only a resumed screen is being looked at; a paused one leaves every conversation free to notify.
        if (!MessengerSyncState.watched) return;
        NativeInboxController.State state = inboxController == null ? null : inboxController.state();
        String thread = state == null ? null : state.selectedThreadId;
        MessengerSyncState.openThread = thread;
        if (thread != null && !thread.equals(announcedThread)) MessageNotifier.cancelThread(getApplicationContext(), thread);
        announcedThread = thread;
    }

    private void closeInbox() {
        if (inboxView == null) return;
        detachInbox();
        if (!isDestroyed() && !signedOut) apply(MessengerSyncState.get());
    }

    private void detachInbox() {
        if (inboxView == null) return;
        inboxView.dispose();
        chatTools = null;
        inboxView = null;
        inboxController = null;
        MessengerSyncState.openThread = null;
        announcedThread = null;
        if (!isDestroyed()) setContentView(statusRoot);
    }

    @Override public void onBackPressed() {
        if (inboxView != null) inboxView.back();
        else super.onBackPressed();
    }

    // The sync writes without going through Java, so tell the open inbox when its counts moved.
    private void publishIfChanged(MessengerSyncState.Snapshot snapshot) {
        if (inboxView == null || inboxPath == null) return;
        // A send in flight is answered through the status; look every poll, it costs one small JSON read.
        inboxView.refreshSend();
        boolean reconnect = lastInboxHandle != snapshot.handle;
        if (reconnect || lastDirectory != snapshot.directory) {
            lastDirectory = snapshot.directory;
            inboxView.refreshHeading();
        }
        if (reconnect || lastAppearance != snapshot.appearance) {
            lastAppearance = snapshot.appearance;
            lastInboxHandle = snapshot.handle;
            inboxView.refreshAppearance();
        }
        if (reconnect || !snapshot.inboxSignature.equals(lastSignature)) {
            lastSignature = snapshot.inboxSignature;
            NativeInbox.Changes.publish(inboxPath, accountId);
        }
        // After publishing, so that one read covers both the new rows and the longer list.
        boolean online = snapshot.canSend(NativeSendFlow.Kind.PLAIN);
        boolean again = reconnect || online && !lastOnline;
        if (again || lastHistory != snapshot.history) inboxView.refreshOlder(again);
        lastHistory = snapshot.history;
        lastOnline = online;
    }

    @Override protected void onResume() {
        super.onResume();
        MessengerSyncState.watched = true;
        // A pause can span several syncs. Re-read once when the screen returns.
        MessageExpiry.resumed();
        if (inboxView != null && inboxPath != null) NativeInbox.Changes.publish(inboxPath, accountId);
        // The day can have turned while the screen was away.
        if (inboxView != null) inboxView.refreshTimes();
        trackOpenThread();
    }

    @Override protected void onPause() {
        if (inboxView != null) inboxView.pauseTyping();
        if (chatTools != null) chatTools.pause();
        // Home before the viewer is back closes it, as it would an open one.
        if (!isChangingConfigurations() && retainedViewer != null && !retainedViewer.leaving) dropRetainedViewer();
        // The service keeps running; it only notifies for a conversation again once this screen is not on it.
        MessengerSyncState.watched = false;
        MessengerSyncState.openThread = null;
        announcedThread = null;
        super.onPause();
    }

    @Override protected void onDestroy() {
        main.removeCallbacks(poll);
        if (!isChangingConfigurations()) dropRetainedViewer();
        if (inboxView != null) { inboxView.dispose(); inboxView = null; inboxController = null; }
        MessengerSyncState.watched = false;
        MessengerSyncState.openThread = null;
        worker.shutdown();
        super.onDestroy();
    }

    private void render(String json) {
        JSONObject s;
        try { s = new JSONObject(json); } catch (Exception e) { status.setText("Status unavailable."); return; }
        String phase = s.optString("phase");
        long threads = s.optLong("threads"), encrypted = s.optLong("encrypted_threads"), messages = s.optLong("messages");
        String counts = threads + " conversations (" + (threads - encrypted) + " without end-to-end encryption, "
                + encrypted + " encrypted). " + messages + " messages saved on this device.";
        switch (phase) {
            case "starting": case "bootstrapping": status.setText("Loading your Facebook session…"); break;
            case "connecting": status.setText("Connecting to Messenger…"); break;
            case "syncing": status.setText("Syncing…"); break;
            case "live": status.setText("Connected."); break;
            case "stopped": status.setText("Stopped."); break;
            case "disconnected": status.setText(s.optBoolean("permanent")
                    ? "Facebook ended this session. Sign out, then sign in again." : "The connection closed."); break;
            case "failed": status.setText(explain(s.optString("error"))); break;
            default: status.setText("Not running.");
        }
        long errors = s.optLong("protocol_errors");
        long synced = s.optLong("databases_synced");
        StringBuilder text = new StringBuilder(counts).append("\nSync groups finished: ").append(synced).append("/3");
        org.json.JSONArray databases = s.optJSONArray("synced_databases");
        if (databases != null && databases.length() > 0) {
            text.append(" (");
            for (int i = 0; i < databases.length(); i++) text.append(i == 0 ? "" : ", ").append(databases.optLong(i));
            text.append(')');
        }
        text.append('.');
        if (errors > 0) text.append("\nUnreadable server messages: ").append(errors).append('.');
        // Details name protocol fields and numbers only, never conversation content.
        org.json.JSONArray details = s.optJSONArray("error_details");
        if (details != null) for (int i = 0; i < details.length(); i++) text.append("\n• ").append(details.optString(i));
        JSONObject e2ee = s.optJSONObject("e2ee");
        String e2eePhase = e2ee == null ? "off" : e2ee.optString("phase", "off");
        if (e2eeKeyUnavailable) {
            text.append("\nEncrypted chats are unavailable: this phone's key for them could not be opened.");
        } else {
            text.append('\n').append(NativeE2eeText.summary(e2eePhase, e2ee == null || e2ee.isNull("error") ? null : e2ee.optString("error"),
                    e2ee == null ? 0 : e2ee.optLong("saved"), e2ee == null ? 0 : e2ee.optLong("decrypt_failures"),
                    e2ee == null ? 0 : e2ee.optLong("unmapped"), e2ee == null ? 0 : e2ee.optLong("other"),
                    e2ee == null ? 0 : e2ee.optLong("missing_target"), sendingOn(), e2ee == null ? 0 : e2ee.optLong("sent")));
        }
        org.json.JSONArray e2eeDetails = e2ee == null ? null : e2ee.optJSONArray("error_details");
        if (e2eeDetails != null) for (int i = 0; i < e2eeDetails.length(); i++) text.append("\n• ").append(e2eeDetails.optString(i));
        org.json.JSONArray sends = e2ee == null ? null : e2ee.optJSONArray("sends");
        if (sends != null && sendingOn()) {
            int shown = 0;
            for (int i = sends.length() - 1; i >= 0 && shown < 5; i--) {
                JSONObject entry = sends.optJSONObject(i);
                if (entry == null || "confirmed".equals(entry.optString("state"))) continue;
                shown++;
                text.append("\n• Send ").append(entry.optLong("request")).append(": ").append(NativeE2eeText.sendState(entry.optString("state"),
                        entry.isNull("reason") ? null : entry.optString("reason"), entry.isNull("code") ? 0 : entry.optLong("code")));
            }
        }
        showSwitch("live".equals(phase) || (!e2eeKeyUnavailable && e2ee != null && !"off".equals(e2eePhase)));
        boolean notifying = MessageNotifier.allowed(this);
        if (!notifying) text.append("\nMessage notifications are off. The connection stays on; allow notifications in Android settings to be told about new messages.");
        notificationSettings.setVisibility(notifying ? View.GONE : View.VISIBLE);
        detail.setText(text);
        enableE2ee.setVisibility(NativeE2eeText.canEnable(e2eePhase) ? View.VISIBLE : View.GONE);
        // Open the inbox only when the session is live. An already open inbox stays open.
        openInbox.setVisibility(phase.equals("live") ? View.VISIBLE : View.GONE);
        if (openChatsWhenLive && pendingThread == null && phase.equals("live")) showInbox();
    }

    private static String explain(String error) {
        switch (error) {
            case "logged_out": return "Facebook says this session is signed out. Sign out here, then sign in again.";
            case "checkpoint": return "Facebook wants you to confirm this sign-in. Complete the check on facebook.com, then sign in again.";
            case "account_mismatch": return "Facebook returned a different account than the saved session.";
            case "invalid_session": return "The saved session is incomplete. Sign out, then sign in again.";
            case "bootstrap_parse": return "Facebook's page changed in a way this version cannot read yet.";
            case "unexpected_page": return "Facebook returned an unexpected page.";
            case "connect": return "The Messenger connection could not be opened.";
            case "gateway": return "The Messenger connection rejected a request.";
            case "http": return "Network error while loading Facebook.";
            case "storage": return "Messages could not be saved on this device.";
            default: return "The connection failed (" + error + ").";
        }
    }
}
