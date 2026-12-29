package org.messengpui.nativeapp;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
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
import android.util.Log;
import android.view.Gravity;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;
import java.io.File;
import java.util.Arrays;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.function.Consumer;
import org.json.JSONObject;

/**
 * The signed-in screen: the saved Facebook web session, which {@link MessengerSyncService} owns and keeps
 * running, the inbox over it, and Settings ({@link SettingsScreen}). Without the inbox it shows the
 * connection: its state, the ways to repair it and the way to Settings.
 *
 * <p>Opening this screen starts the service if it is not running; leaving it does not stop the
 * session. The screen reads the service's content-free status from {@link MessengerSyncState}. If no
 * session is saved, this opens {@link WebSessionLoginActivity} first. The connection page shows only
 * counts and states. Threads and plain-text messages go into a per-account inbox database. The per-account
 * "Allow sending" in Settings enables outgoing messages, reactions and plain read marks.
 * See {@link NativeSendBar}. A tap on a message notification opens
 * this screen on that conversation. With app lock on ({@link LockGate}), nothing of a chat is built until
 * the phone's check passed. A chat can also be in a bubble ({@link BubbleActivity}).
 */
public final class WebSessionStatusActivity extends Activity {
    /** Extra naming the conversation a message notification opens. */
    static final String EXTRA_THREAD = "thread_id";
    static final String EXTRA_REMINDER = "reminder_message";
    static final String EXTRA_CHATS = "open_chats";
    /** An {@link IncomingLink.Place} to show over the chats, and the name New message starts with. */
    static final String EXTRA_PLACE = "place", EXTRA_FIND = "find";
    /** Set by a conversation shortcut, which can outlive the account that published it. */
    static final String EXTRA_ACCOUNT = "shortcut_account";
    private static final int SIGN_IN_REQUEST = 1, NOTIFICATION_REQUEST = 2;
    private static final long POLL_MS = 1000;
    /** How long a freshly requested service may take to report in before the screen calls it disconnected. */
    private static final long START_GRACE_MS = 4_000;
    private static final String ASKED_NOTIFICATIONS = "asked_post_notifications";
    /** How long sign-out waits for Messenger to answer the request to remove this phone. */
    private static final long E2EE_REMOVAL_MS = 15_000;
    private static final long SIGN_OUT_CHECK_MS = 200;
    private static final String STATE_SETTINGS = "settings", STATE_BACK_TO_SETTINGS = "back_to_settings",
            STATE_SIGNED_OUT = "signed_out";
    // How the last sign-out of this process ended, for a screen recreated meanwhile. Null while it runs.
    private static volatile Boolean signOutCleared;
    private static volatile String signOutRemoval = "";

    private final Handler main = new Handler(Looper.getMainLooper());
    /** Light or dark to match the system, resolved when the screen is created; a change recreates it. */
    private Palette palette = Palette.LIGHT;
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    /** The account's Active Status waits on the network, so it has a thread of its own. */
    private final ExecutorService activeWorker = Executors.newSingleThreadExecutor();
    private TextView status, detail, openInbox, enableE2ee, connect, signInAgain, notificationSettings, logOut;
    /** This account's switches are offered in Settings. See {@link #showSwitch}. */
    private boolean switchesShown;
    private SettingsScreen settings;
    private RestoreScreen restoring;
    private AlertDialog logOutQuestion, activeQuestion;
    /** A change of the account's Active Status is on its way. */
    private boolean activeBusy;
    /** Settings led to the connection page, so Back there returns to them. */
    private boolean backToSettings;
    /** The inbox was open before the screen was recreated, so it comes back before the session is live. */
    private boolean reopenInbox;
    /** A sign-out from this screen removed the account from the phone. */
    private boolean loggedOut;
    private android.widget.ScrollView statusRoot;
    private String accountId;
    private boolean signInAttempted, e2eeKeyUnavailable, signedOut;
    private boolean openChatsWhenReady;
    private long requestedAt;
    // The inbox replaces this screen's content but never ends the session the service owns.
    private NativeInboxView inboxView;
    private WebChatTools chatTools;
    private NativeInboxController inboxController;
    private String inboxPath, pendingThread, announcedThread, pendingPlace, pendingFind;
    private String pendingAccount, pendingReminder;
    private NativeInboxController.SavedState retainedInbox;
    /** The media viewer as it was before a turn, until the inbox is back to show it. */
    private ViewerKept retainedViewer;
    /** A photo that was in the editor when the screen was taken down to be made again. */
    private PhotoDraft retainedPhoto;
    /** The chat whose details screen was open before a rotation. */
    private String retainedDetails;
    private final InboxFollow follow = new InboxFollow();
    private final MessengerSyncState.Screen seen = new MessengerSyncState.Screen(false);
    private NativeSendFlow.Tracking sends = new NativeSendFlow.Tracking();
    private final LockGate gate = new LockGate(this, this::hideChats, this::showChats,
            () -> moveTaskToBack(true));

    private static final class Retained {
        final String account;
        final NativeInboxController.SavedState inbox;
        final NativeSendFlow.Tracking sends;
        final ViewerKept viewer;
        final PhotoDraft photo;
        final String details;
        final boolean open;
        Retained(String account, NativeInboxController.SavedState inbox, NativeSendFlow.Tracking sends,
                ViewerKept viewer, PhotoDraft photo, String details, boolean open) {
            this.photo = photo;
            this.open = open;
            this.account = account;
            this.inbox = inbox;
            this.sends = sends;
            this.viewer = viewer;
            this.details = details;
        }
    }

    /** Between onStart and onStop. Out of sight only news is looked at, unless something is being sent. */
    private boolean started;

    /** The buttons of the other accounts, below a login that no longer works. */
    private LinearLayout others;
    private boolean othersShown;

    /** The service has news: look now. The slower poll covers what changes without any. */
    private final Runnable news = () -> {
        main.removeCallbacks(this.poll);
        main.post(this.poll);
    };

    private final Runnable poll = new Runnable() {
        @Override public void run() {
            if (isDestroyed() || signedOut) return;
            main.removeCallbacks(this);
            apply(MessengerSyncState.get());
            trackOpenThread();
            if (started || MessengerSyncState.get().sending) main.postDelayed(this, POLL_MS);
        }
    };

    @Override protected void attachBaseContext(Context base) {
        super.attachBaseContext(base);
        DarkMode.attach(this, base);
    }

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        Object retained = getLastNonConfigurationInstance();
        if (retained instanceof Retained && !MessengerSyncState.signingOut) {
            Retained previous = (Retained) retained;
            accountId = previous.account;
            retainedInbox = previous.inbox;
            sends = previous.sends;
            retainedViewer = previous.viewer;
            retainedPhoto = previous.photo;
            retainedDetails = previous.details;
            reopenInbox = previous.open;
        } else if (retained instanceof Retained) {
            Retained left = (Retained) retained;
            if (left.viewer != null) left.viewer.release();
            if (left.photo != null) left.photo.release();
        }
        palette = Palette.forUiMode(getResources().getConfiguration().uiMode);
        float density = getResources().getDisplayMetrics().density;
        int pad = Math.round(20 * density);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setFitsSystemWindows(true);
        root.setPadding(pad, pad, pad, pad);
        TextView title = new TextView(this);
        title.setText("Connection");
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
        // For a device that could not be registered by itself after the login, or was removed since.
        enableE2ee = action("Enable encrypted chats", this::enableEncryptedChats);
        enableE2ee.setVisibility(View.GONE);
        actions.addView(enableE2ee);
        // Shown only when the service has stopped, for example after Disconnect on its notification.
        connect = action("Connect", this::reconnectService);
        connect.setVisibility(View.GONE);
        actions.addView(connect);
        // Facebook ended the session. The chats, keys and settings of this phone stay for the same account.
        signInAgain = action("Log in again", this::signInAgain);
        signInAgain.setVisibility(View.GONE);
        actions.addView(signInAgain);
        others = new LinearLayout(this);
        others.setOrientation(LinearLayout.VERTICAL);
        others.setGravity(Gravity.END);
        actions.addView(others);
        notificationSettings = action("Notification settings", this::openNotificationSettings);
        notificationSettings.setVisibility(View.GONE);
        actions.addView(notificationSettings);
        actions.addView(action("Settings", this::openSettings));
        logOut = action("Log out", this::askLogOut);
        actions.addView(logOut);
        actions.addView(action("Close", this::finish));
        root.addView(title);
        root.addView(status);
        root.addView(detail);
        root.addView(actions);
        statusRoot = new android.widget.ScrollView(this);
        FullScreen.paint(this, statusRoot, palette);
        statusRoot.setFitsSystemWindows(true);
        root.setFitsSystemWindows(false);
        statusRoot.addView(root);
        setContentView(statusRoot);
        CallBar.over(getWindow());
        status.setText("Loading the saved session…");
        ScreenParts.heading(title);
        backToSettings = state != null && state.getBoolean(STATE_BACK_TO_SETTINGS);
        renewing = state != null && state.getBoolean(STATE_RENEWING);
        // A redraw after Log out, as from Dark mode, must not sign in again.
        signedOut = state != null && state.getBoolean(STATE_SIGNED_OUT)
                && (MessengerSyncState.signingOut || signOutCleared != null);
        // A chat asked for and not opened yet, as behind the lock, outlives a redraw.
        pendingThread = state == null ? getIntent().getStringExtra(EXTRA_THREAD) : state.getString(EXTRA_THREAD);
        pendingAccount = state == null ? getIntent().getStringExtra(EXTRA_ACCOUNT) : state.getString(EXTRA_ACCOUNT);
        pendingReminder = state == null ? getIntent().getStringExtra(EXTRA_REMINDER) : state.getString(EXTRA_REMINDER);
        pendingPlace = state == null ? getIntent().getStringExtra(EXTRA_PLACE) : state.getString(EXTRA_PLACE);
        pendingFind = state == null ? getIntent().getStringExtra(EXTRA_FIND) : state.getString(EXTRA_FIND);
        openChatsWhenReady = state == null ? getIntent().getBooleanExtra(EXTRA_CHATS, false)
                : state.getBoolean(EXTRA_CHATS, false);
        if (signedOut) {
            signOutWatch.run();
        } else {
            startService();
            MessengerSyncState.listen(news);
            main.post(poll);
        }
        if (state != null && state.getBoolean(STATE_SETTINGS)) openSettings();
    }

    @Override protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putBoolean(EXTRA_CHATS, !signedOut && (openChatsWhenReady || reopenInbox || inboxView != null));
        state.putString(EXTRA_THREAD, pendingThread);
        state.putString(EXTRA_PLACE, pendingPlace);
        state.putString(EXTRA_FIND, pendingFind);
        state.putBoolean(STATE_RENEWING, renewing);
        state.putString(EXTRA_ACCOUNT, pendingAccount);
        state.putString(EXTRA_REMINDER, pendingReminder);
        state.putBoolean(STATE_SETTINGS, settings != null);
        state.putBoolean(STATE_BACK_TO_SETTINGS, backToSettings);
        state.putBoolean(STATE_SIGNED_OUT, signedOut);
    }

    /** Keep the pane, scroll anchor and request tracking only through in-process recreation. */
    @Override public Object onRetainNonConfigurationInstance() {
        if (signedOut || MessengerSyncState.signingOut || accountId == null) return null;
        ViewerKept open = chatTools == null ? null : chatTools.keepViewer();
        PhotoDraft editing = chatTools == null ? null : chatTools.keepPhoto();
        String details = chatTools == null ? retainedDetails : chatTools.detailsThread();
        return new Retained(accountId, inboxView == null ? retainedInbox : inboxView.saveState(), sends,
                open == null ? retainedViewer : open, editing == null ? retainedPhoto : editing, details,
                inboxView != null || reopenInbox);
    }

    /** A tap on a message notification while this screen is already open. */
    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        openChatsWhenReady = intent.getBooleanExtra(EXTRA_CHATS, false);
        closeSettings();
        backToSettings = false;
        String thread = intent.getStringExtra(EXTRA_THREAD);
        pendingReminder = intent.getStringExtra(EXTRA_REMINDER);
        pendingPlace = intent.getStringExtra(EXTRA_PLACE);
        pendingFind = intent.getStringExtra(EXTRA_FIND);
        if (pendingPlace != null) pendingAccount = intent.getStringExtra(EXTRA_ACCOUNT);
        if (thread != null) { pendingThread = thread; pendingAccount = intent.getStringExtra(EXTRA_ACCOUNT); apply(MessengerSyncState.get()); }
        else if (openChatsWhenReady) {
            pendingThread = null;
            if (inboxView == null) apply(MessengerSyncState.get());
            else {
                openChatsWhenReady = false;
                inboxView.showChats();
                openPendingPlace();
            }
        }
    }

    private TextView action(String label, Runnable click) {
        TextView view = new TextView(this);
        int pad = Math.round(12 * getResources().getDisplayMetrics().density);
        view.setText(label);
        view.setTextColor(palette.link);
        view.setTextSize(16);
        view.setPadding(pad, pad, pad, pad);
        view.setMinHeight(ScreenParts.dp(this, 48));
        view.setGravity(Gravity.CENTER_VERTICAL);
        view.setFocusable(true);
        view.setOnClickListener(v -> click.run());
        return view;
    }

    private static final String RESTRICTED_TOLD = "restricted_told";

    private boolean restricted() {
        android.app.ActivityManager manager = getSystemService(android.app.ActivityManager.class);
        return android.os.Build.VERSION.SDK_INT >= 28 && manager != null && manager.isBackgroundRestricted();
    }

    private void openAppSettings() {
        try {
            startActivity(new Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                    android.net.Uri.fromParts("package", getPackageName(), null)));
        } catch (RuntimeException unavailable) { /* No such screen on this phone. */ }
    }

    /** Android's list of the web addresses this app may open. Only the person can turn them on there. */
    private void openLinkSettings() {
        try {
            startActivity(new Intent(android.provider.Settings.ACTION_APP_OPEN_BY_DEFAULT_SETTINGS,
                    android.net.Uri.fromParts("package", getPackageName(), null)));
        } catch (RuntimeException unavailable) { openAppSettings(); }
    }

    /** Said once each time Android starts to restrict the app: without it messages just seem not to come. */
    private void warnRestricted() {
        android.content.SharedPreferences saved = getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE);
        boolean restricted = restricted(), told = saved.getBoolean(RESTRICTED_TOLD, false);
        if (!restricted && told) saved.edit().remove(RESTRICTED_TOLD).apply();
        if (!restricted || told || accountId == null || signedOut || isFinishing()) return;
        saved.edit().putBoolean(RESTRICTED_TOLD, true).apply();
        new ChatQuestion(this).setTitle(SettingsRows.BACKGROUND_ROW)
                .setMessage("This phone stops the app in the background, so new messages and notifications wait until "
                        + "you open it. You can choose another setting under battery usage.")
                .setNegativeButton("Not now", null)
                .setPositiveButton("Open settings", (dialog, which) -> openAppSettings())
                .show();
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
        if (request == WebChatTools.CAMERA_REQUEST && chatTools != null) chatTools.cameraPermissionResult(results);
        if (request == RecentMedia.REQUEST && chatTools != null) chatTools.galleryPermissionResult(results);
        if (request == LocationPrompt.REQUEST && chatTools != null) chatTools.locationPermissionResult(results);
    }

    private void openNotificationSettings() {
        try {
            startActivity(new Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, getPackageName()));
        } catch (RuntimeException e) {
            Toast.makeText(this, "Notification settings could not be opened.", Toast.LENGTH_SHORT).show();
        }
    }

    /** Shows what the service reports. The service does the loading, so this only reads. */
    private void apply(MessengerSyncState.Snapshot snapshot) {
        if (turnedTo != null && (snapshot.phase == MessengerSyncState.Phase.NO_SESSION || snapshot.phase == MessengerSyncState.Phase.BROKEN
                || turnedTo.equals(snapshot.account))) turnedTo = null;
        if (accountId != null && (snapshot.phase == MessengerSyncState.Phase.NO_SESSION
                || snapshot.phase == MessengerSyncState.Phase.BROKEN || snapshot.rejected()
                || snapshot.account != null && !accountId.equals(snapshot.account))) {
            detachInbox();
            // A notice of the account that opens now is what it was opened for.
            if (pendingAccount == null || !pendingAccount.equals(snapshot.account)) {
                pendingThread = null;
                pendingPlace = null;
                pendingReminder = null;
            }
            retainedInbox = null;
            dropRetainedViewer();
            dropRetainedPhoto();
            retainedDetails = null;
            sends = new NativeSendFlow.Tracking();
            accountId = null;
            reopenInbox = false;
            backToSettings = false;
            closeSettings();
            if (logOutQuestion != null) logOutQuestion.dismiss();
            if (activeQuestion != null) activeQuestion.dismiss();
            ActiveStatus.forget();
            showSwitch(false);
            detail.setText("");
        }
        if (inboxView != null && (snapshot.phase != MessengerSyncState.Phase.RUNNING || snapshot.status == null))
            inboxView.refreshSend();
        signInAgain.setVisibility(snapshot.rejected() ? View.VISIBLE : View.GONE);
        boolean stuck = snapshot.rejected() || snapshot.phase == MessengerSyncState.Phase.BROKEN
                || snapshot.phase == MessengerSyncState.Phase.NO_SESSION && signInReturned;
        if (stuck != othersShown) showOthers(othersShown = stuck);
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
                status.setText("The saved session could not be read. Log out, then log in again.");
                break;
            case RUNNING:
                connect.setVisibility(View.GONE);
                if (snapshot.rejected()) {
                    openInbox.setVisibility(View.GONE);
                    // Preserve the reason and the recovery directions for a checkpoint or account mismatch.
                    render(snapshot.status);
                    showSwitch(false);
                    enableE2ee.setVisibility(View.GONE);
                    break;
                }
                boolean known = accountId != null;
                accountId = snapshot.account;
                if (!known) warnRestricted();
                e2eeKeyUnavailable = snapshot.e2eeKeyUnavailable;
                boolean ready = snapshot.canOpenInbox(accountId);
                openInbox.setVisibility(ready ? View.VISIBLE : View.GONE);
                if (snapshot.status != null) {
                    // Settings over the inbox need the switches' rule kept current too.
                    if (inboxView == null || settings != null) render(snapshot.status);
                    if (inboxView != null) publishIfChanged(snapshot);
                }
                if (!ready) break;
                openPendingThread();
                // The chats are what this screen is for, also while the session is still catching up. The page
                // under them stays only for someone who came to it from Settings.
                if (pendingThread == null && (!backToSettings || openChatsWhenReady || reopenInbox)) showInbox();
                openPendingPlace();
                offerRestore(snapshot);
                break;
        }
        if (snapshot.phase != MessengerSyncState.Phase.RUNNING) dropRetainedViewer();
        if (settings != null) settings.refresh();
        // On the way to the chats there is nothing to read or press here.
        boolean passing = !backToSettings && (snapshot.phase == MessengerSyncState.Phase.STARTING
                || snapshot.phase == MessengerSyncState.Phase.IDLE && connect.getVisibility() != View.VISIBLE
                || snapshot.phase == MessengerSyncState.Phase.NO_SESSION && !signInReturned
                || snapshot.phase == MessengerSyncState.Phase.RUNNING && !snapshot.rejected());
        statusRoot.setVisibility(passing ? View.INVISIBLE : View.VISIBLE);
    }

    /** Whether the login page came back without a session. */
    private boolean signInReturned;

    private void dropRetainedViewer() {
        if (retainedViewer != null) retainedViewer.release();
        retainedViewer = null;
    }

    /** The photo itself stays with the message box of its chat. */
    private void dropRetainedPhoto() {
        retainedPhoto = null;
    }

    /** Saves the choice for this account and applies it to the running session at once. */
    private void setSending(boolean on) {
        if (accountId == null || signedOut) return;
        NativeSendSetting.set(NativeSendSetting.of(getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE)), accountId, on);
        MessengerSyncState.Snapshot current = MessengerSyncState.get();
        if (accountId.equals(current.account) && current.handle != 0) NativeWebSession.setAllowSendNative(current.handle, on);
        if (!on && inboxView != null) inboxView.refreshSend();
    }

    private boolean sendingOn() {
        return NativeSendSetting.allowed(NativeSendSetting.of(getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE)), accountId);
    }

    private void showSwitch(boolean visible) { switchesShown = visible; }

    private void setShareActivity(boolean on) {
        if (!sendingOn()) return;
        NativeSendSetting.shareActivity(NativeSendSetting.of(getSharedPreferences(
                MessengerSyncService.PREFERENCES, MODE_PRIVATE)), accountId, on);
        MessengerSyncState.Snapshot current = MessengerSyncState.get();
        if (accountId.equals(current.account) && current.handle != 0)
            NativeWebSession.setActivityNative(current.handle, on);
    }

    private void openSettings() {
        if (settings != null || isFinishing() || isDestroyed()) return;
        settings = new SettingsScreen(this, palette, new SettingsHost(), () -> settings = null);
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        // The status may not have been rendered since the inbox opened.
        if (!signedOut && snapshot.phase == MessengerSyncState.Phase.RUNNING && snapshot.status != null
                && accountId != null && accountId.equals(snapshot.account)) render(snapshot.status);
        settings.show();
        readOwnActive();
    }

    /**
     * Asks Messenger whether the account shows as active, once Settings opens; the session answers
     * again from memory when it was asked less than a minute ago. A read, so it needs no switch.
     */
    private void readOwnActive() {
        final long handle = MessengerSyncState.get().handle;
        final String account = accountId;
        if (handle == 0 || signedOut || account == null || MessengerSyncState.signingOut) return;
        activeWorker.execute(() -> {
            String[] said = null;
            try { said = NativeCatalog.activeStatusNative(handle); }
            catch (RuntimeException | LinkageError unreadable) { /* Not known. */ }
            final ActiveStatus.State state = ActiveStatus.read(said);
            main.post(() -> {
                if (isDestroyed() || signedOut || !account.equals(accountId) || handle != MessengerSyncState.get().handle)
                    return;
                ActiveStatus.set(handle, state);
                Log.i(ActiveStatus.LOG_TAG, ActiveStatus.readLine(state));
                if (settings != null) settings.refresh();
            });
        });
    }

    /** The person moved the Active Status switch. Nothing leaves without Allow sending, and turning off is asked about. */
    private void changeOwnActive(boolean on) {
        if (accountId == null || signedOut || MessengerSyncState.signingOut || activeBusy) return;
        switch (ActiveStatus.choose(sendingOn(), ActiveStatus.state(MessengerSyncState.get().handle), on)) {
            case NEEDS_SENDING:
                Toast.makeText(this, ActiveStatus.SENDING_OFF, Toast.LENGTH_SHORT).show();
                break;
            case ASK_FIRST:
                if (activeQuestion != null && activeQuestion.isShowing()) break;
                activeQuestion = ActiveStatusQuestion.show(new ChatQuestion(this), () -> sendOwnActive(false));
                break;
            case CHANGE:
                sendOwnActive(true);
                break;
            default:
                break;
        }
    }

    /** One change, then the read back. The session refuses it again unless Allow sending is on and it is live. */
    private void sendOwnActive(boolean on) {
        final long handle = MessengerSyncState.get().handle;
        final String account = accountId;
        if (handle == 0 || signedOut || account == null || MessengerSyncState.signingOut || activeBusy || !sendingOn())
            return;
        activeBusy = true;
        if (settings != null) settings.refresh();
        activeWorker.execute(() -> {
            String[] said = null;
            try { said = NativeCatalog.setActiveStatusNative(handle, on); }
            catch (RuntimeException | LinkageError unreadable) { /* Reads as failed. */ }
            final ActiveStatus.Result result = ActiveStatus.result(said);
            main.post(() -> {
                activeBusy = false;
                if (isDestroyed() || signedOut || !account.equals(accountId) || handle != MessengerSyncState.get().handle)
                    return;
                ActiveStatus.set(handle, ActiveStatus.after(ActiveStatus.state(handle), result));
                Log.i(ActiveStatus.LOG_TAG, ActiveStatus.changeLine(on, result));
                Toast.makeText(this, ActiveStatus.message(result.outcome), Toast.LENGTH_SHORT).show();
                if (settings != null) settings.refresh();
            });
        });
    }

    private void closeSettings() {
        if (restoring != null) restoring.dismiss();
        if (settings != null) settings.dismiss();
    }

    private SettingsRows.Facts facts() {
        SettingsRows.Facts facts = new SettingsRows.Facts();
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        JSONObject s = null;
        try { if (snapshot.status != null) s = new JSONObject(snapshot.status); }
        catch (Exception unreadable) { /* As if none had arrived. */ }
        facts.connection = SettingsRows.connection(MessengerSyncState.signingOut, loggedOut, snapshot.phase,
                !signedOut && SystemClock.elapsedRealtime() - requestedAt < START_GRACE_MS,
                s == null ? null : s.optString("phase"), s == null ? "" : s.optString("error"),
                s != null && s.optBoolean("permanent"));
        boolean account = accountId != null && !signedOut;
        facts.lists = account && (inboxView != null || snapshot.canOpenInbox(accountId));
        facts.switches = account && switchesShown;
        if (facts.switches) {
            facts.previews = new ChatAlerts(this, accountId).previews();
            facts.bubbles = Bubbles.supported(this);
            facts.bubblesChosen = Bubbles.chosen(this);
            facts.bubblesAllowed = Bubbles.allowed(this);
            facts.sending = sendingOn();
            facts.sharing = NativeSendSetting.sharesActivity(NativeSendSetting.of(
                    getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE)), accountId);
        }
        facts.account = account;
        try {
            String version = getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
            if (version != null) facts.version = version;
        } catch (android.content.pm.PackageManager.NameNotFoundException | RuntimeException unknown) { /* No row. */ }
        facts.appLock = LockGate.on(this);
        facts.screenLock = LockGate.screenLock(this);
        facts.lockAfter = AppLock.label(LockGate.after(this));
        facts.notifications = MessageNotifier.allowed(this);
        facts.restricted = restricted();
        facts.links = android.os.Build.VERSION.SDK_INT >= 31;
        facts.loggedOut = loggedOut;
        facts.dark = DarkMode.choice(DarkMode.of(this));
        facts.appIcon = AppIcon.LABELS[AppIcon.chosen(this)];
        facts.canSavePhotos = SavePhotos.supported();
        facts.savePhotos = SavePhotos.on(this);
        facts.emoticons = Emoticons.on(this);
        facts.dataSaver = DataSaver.chosen(this);
        facts.androidSaver = DataSaver.androidSaver(this);
        facts.seeActive = ChatPresence.chosen(this);
        facts.stories = StoryFeed.chosen(this);
        facts.ownActive = ActiveStatus.state(snapshot.handle);
        facts.ownActiveBusy = activeBusy;
        return facts;
    }

    private final class SettingsHost implements SettingsScreen.Host {
        @Override public SettingsRows.Facts facts() { return WebSessionStatusActivity.this.facts(); }
        @Override public String account() { return accountId; }

        @Override public void name(Consumer<String> done) {
            final String account = accountId;
            final String inbox = new File(getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getAbsolutePath();
            if (signedOut || account == null) return;
            worker.execute(() -> {
                String saved = null;
                try { saved = NativePeople.ownNameNative(inbox, account); }
                catch (RuntimeException | LinkageError unreadable) { /* No name is shown. */ }
                String name = SettingsRows.accountName(saved, account);
                main.post(() -> { if (!isDestroyed() && !signedOut) done.accept(name); });
            });
        }

        @Override public void avatar(TextView picture) {
            if (chatTools != null) chatTools.ownAvatar(picture);
        }

        @Override public void press(SettingsRows.Id id) {
            switch (id) {
                case SOUNDS: openNotificationSettings(); break;
                case BACKGROUND: openAppSettings(); break;
                case LINKS: openLinkSettings(); break;
                case BLOCKED: if (openChatTools()) chatTools.showBlocked(); break;
                case RESTRICTED: if (openChatTools()) chatTools.showRestricted(thread -> openFromSettings(thread)); break;
                case RESTORE: openRestore(); break;
                case DELIVERY: ChatLinks.open(WebSessionStatusActivity.this, SettingsRows.DELIVERY_PAGE); break;
                case OWN_LINK: if (openChatTools()) chatTools.showOwnLink(); break;
                case CONNECTION: showConnection(); break;
                case LOG_OUT: askLogOut(); break;
                default: break;
            }
        }

        @Override public void lockAfter(long delay) {
            if (!signedOut) LockGate.saveDelay(WebSessionStatusActivity.this, delay);
        }

        @Override public void set(SettingsRows.Id id, boolean on) {
            if (id == SettingsRows.Id.DATA_SAVER) {
                // Takes effect within a moment: the network is asked about every few seconds.
                DataSaver.choose(WebSessionStatusActivity.this, on);
                return;
            }
            if (id == SettingsRows.Id.SAVE_PHOTOS) {
                SavePhotos.choose(WebSessionStatusActivity.this, on);
                return;
            }
            if (id == SettingsRows.Id.EMOTICONS) {
                Emoticons.choose(WebSessionStatusActivity.this, on);
                return;
            }
            if (id == SettingsRows.Id.APP_LOCK) {
                setAppLock(on);
                return;
            }
            if (id == SettingsRows.Id.SEE_ACTIVE) {
                ChatPresence.choose(WebSessionStatusActivity.this, on);
                return;
            }
            if (id == SettingsRows.Id.STORIES) {
                StoryFeed.choose(WebSessionStatusActivity.this, on);
                if (inboxView != null) inboxView.presenceChanged();
                return;
            }
            if (id == SettingsRows.Id.OWN_ACTIVE) {
                changeOwnActive(on);
                return;
            }
            if (!switchesShown || signedOut || accountId == null || MessengerSyncState.signingOut) return;
            if (id == SettingsRows.Id.SENDING) setSending(on);
            else if (id == SettingsRows.Id.ACTIVITY) setShareActivity(on);
            else if (id == SettingsRows.Id.PREVIEWS) {
                new ChatAlerts(WebSessionStatusActivity.this, accountId).previews(on);
                if (!on) MessageNotifier.hidePreviews(WebSessionStatusActivity.this);
            } else if (id == SettingsRows.Id.BUBBLES) {
                Bubbles.choose(WebSessionStatusActivity.this, on);
                if (!on) MessageNotifier.closeBubbles(WebSessionStatusActivity.this, accountId);
                else if (!Bubbles.allowed(WebSessionStatusActivity.this)) Bubbles.settings(WebSessionStatusActivity.this);
            }
        }

        @Override public void dark(DarkMode.Choice choice) { DarkMode.apply(WebSessionStatusActivity.this, choice); }
    }

    private void openRestore() { openRestore(null); }

    private void openRestore(Runnable chose) {
        if (restoring != null || signedOut || accountId == null || MessengerSyncState.signingOut) return;
        restoring = new RestoreScreen(this, palette, chose, () -> restoring = null);
        restoring.show();
    }

    /** The session whose secure storage was looked up for {@link #offerRestore}. */
    private static long restoreLookedUp;

    /**
     * Once after logging in, over the chat list: older encrypted messages come only with the account's PIN, and
     * few would look for that in Settings. The chats themselves offer it from then on.
     */
    private void offerRestore(MessengerSyncState.Snapshot snapshot) {
        if (!snapshot.sealedOnline() || !snapshot.live() || inboxView == null) return;
        RestoreHistory now = RestoreHistory.read(NativeRestore.stateNative(snapshot.handle));
        if (now != null && now.stage == RestoreHistory.UNKNOWN && restoreLookedUp != snapshot.handle
                && NativeRestore.startNative(snapshot.handle, RestoreHistory.LOOK, new byte[0]))
            restoreLookedUp = snapshot.handle;
        if (!RestoreHistory.offers(now) || !hasWindowFocus() || gate.locked() || settings != null || restoring != null
                || pendingThread != null || !inboxView.onChatList()) return;
        SharedPreferences kept = getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE);
        String asked = RestoreHistory.askedKey(accountId);
        if (!kept.getBoolean(asked, false)) openRestore(() -> kept.edit().putBoolean(asked, true).apply());
    }

    /** Settings can be over the connection page, where no chat list is up: these rows need its tools. */
    private boolean openChatTools() {
        if (chatTools == null) showInbox();
        return chatTools != null;
    }

    /** A chat picked on a screen over Settings, opened as a notification's is. */
    private void openFromSettings(String thread) {
        pendingThread = thread;
        pendingReminder = null;
        pendingAccount = accountId;
        openPendingThread();
    }

    /** The page under the inbox: state, diagnostics and the ways to repair the connection. */
    private void showConnection() {
        closeSettings();
        if (inboxView == null) return;
        retainedInbox = inboxView.saveState();
        backToSettings = true;
        closeInbox();
    }

    private void askLogOut() {
        if (MessengerSyncState.signingOut || isFinishing() || isDestroyed()
                || logOutQuestion != null && logOutQuestion.isShowing()) return;
        logOutQuestion = LogOutQuestion.show(this, this::signOut);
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

    /** Set while the login page is open for a session that Facebook ended. */
    private static final String STATE_RENEWING = "renewing";
    private boolean renewing;

    private void signInAgain() {
        if (signedOut || MessengerSyncState.signingOut || !MessengerSyncState.get().rejected()) return;
        renewing = true;
        startActivityForResult(new Intent(this, WebSessionLoginActivity.class), SIGN_IN_REQUEST);
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (gate.result(request, result)) return;
        if (request == LockGate.CONFIRM_REQUEST) {
            Runnable passed = confirmed;
            confirmed = null;
            if (result == RESULT_OK && passed != null) passed.run();
            return;
        }
        if (chatTools != null && chatTools.result(request, result, data)) return;
        if (request != SIGN_IN_REQUEST) return;
        boolean again = renewing;
        renewing = false;
        signInReturned = result != RESULT_OK;
        if (result == RESULT_OK && again) {
            // One that was added during a call waits in the list.
            if (turnRefused() == null) turned();
            // The call began just after the new one was opened: the account of the call stays open.
            else if (accountId != null) Accounts.open(getNoBackupFilesDir(), accountId);
        } else if (result == RESULT_OK) startService();
        else if (result == WebSessionLoginActivity.RESULT_STORAGE_FAILED && again)
            Toast.makeText(this, "The session could not be saved on this device.", Toast.LENGTH_LONG).show();
        else if (result == WebSessionLoginActivity.RESULT_STORAGE_FAILED)
            status.setText("The session could not be saved on this device.");
        else if (again) return;
        else finish();
    }

    @SuppressWarnings("deprecation")
    @Override public void startActivityForResult(Intent intent, int request, Bundle options) {
        super.startActivityForResult(intent, request, options);
        gate.errand();
    }

    /** The lock came on: nothing of a chat stays built. Where the person was comes back afterwards. */
    private void hideChats() {
        closeSettings();
        if (logOutQuestion != null) logOutQuestion.dismiss();
        if (activeQuestion != null) activeQuestion.dismiss();
        dropRetainedViewer();
        dropRetainedPhoto();
        if (inboxView == null) return;
        // Also writes a draft that has not been saved yet.
        retainedInbox = inboxView.saveState();
        retainedDetails = chatTools.detailsThread();
        reopenInbox = true;
        detachInbox();
    }

    private void showChats() {
        if (!signedOut) apply(MessengerSyncState.get());
    }

    /** What a passed check does, below Android 11 where the answer comes back as a result. */
    private Runnable confirmed;

    /** Turns app lock on or off. Either way the phone's check comes first. */
    private void setAppLock(boolean on) {
        if (accountId == null || signedOut || !LockGate.screenLock(this)) return;
        Runnable change = () -> {
            if (accountId == null || signedOut || isDestroyed()) return;
            LockGate.save(this, on);
            AppLock.PROCESS.unlocked();
            gate.secure();
            if (on) {
                // Names and text in notifications and shortcuts would show past the lock.
                new ChatAlerts(this, accountId).previews(false);
                for (Accounts.Account one : Accounts.read(getNoBackupFilesDir()).all) new ChatAlerts(this, one.id).previews(false);
                MessageNotifier.hidePreviews(this);
            }
            if (settings != null) settings.refresh();
        };
        confirmed = change;
        LockGate.confirm(this, on ? "Turn on app lock" : "Turn off app lock", change);
    }

    private void signOut() {
        closeSettings();
        // Take the session over from the poll loop and keep the service from reconnecting under it.
        MessengerSyncState.unlisten(news);
        main.removeCallbacks(poll);
        statusRoot.setVisibility(View.VISIBLE);
        signedOut = true;
        loggedOut = false;
        CallService.stop(this);
        signOutCleared = null;
        signOutRemoval = "";
        MediaSends.forget();
        retainedInbox = null;
        dropRetainedViewer();
        dropRetainedPhoto();
        retainedDetails = null;
        sends = new NativeSendFlow.Tracking();
        BubbleActivity.forget();
        ActiveStatus.forget();
        MessengerSyncState.signingOut = true;
        NativeChatDrafts.signingOut();
        LaterSends.forget();
        // Large attachments on their way or held go first, whoever is showing them.
        MediaTransfer.cancelAll();
        MediaData.revokeAll();
        // Log out in Settings has the inbox open underneath. No draft can be written back now.
        detachInbox();
        pendingThread = null;
        pendingPlace = null;
        pendingReminder = null;
        reopenInbox = false;
        backToSettings = false;
        final long session = MessengerSyncState.get().handle;
        final Context app = getApplicationContext();
        enableE2ee.setVisibility(View.GONE);
        connect.setVisibility(View.GONE);
        openInbox.setVisibility(View.GONE);
        showSwitch(false);
        detail.setText("");
        final String account = accountId;
        final File dir = getNoBackupFilesDir();
        final int slot = Accounts.read(dir).open;
        final NativeSessionStore store = NativeSessionStore.forWebSession(getApplicationContext(), slot);
        final NativeSessionStore keyStore = NativeSessionStore.forE2eeDeviceKey(getApplicationContext(), slot);
        worker.execute(() -> {
            // First ask the encrypted client to remove this phone from the Messenger devices. Whatever
            // happens there, the local sign-out below goes ahead.
            int removal = 0;
            boolean cleared = false;
            try {
                if (session != 0) {
                    removal = NativeWebSession.signOutE2eeNative(session, E2EE_REMOVAL_MS);
                    NativeWebSession.stopNative(session);
                }
                // The session is over: end the service and take its notifications down before the account goes.
                SyncRestart.clear(SyncRestartReceiver.store(app.getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE)));
                MessengerSyncService.stop(app);
                MessageNotifier.cancelAllMessages(app);
                String owner = account;
                if (owner == null) {
                    try (NativeSessionStore.Candidate candidate = store.readCandidate()) {
                        if (candidate != null) owner = candidate.accountId();
                    }
                }
                ReminderReceiver.clear(app, owner);
                // The device state and its key go with the session. The web cookies are cleared last.
                if (owner != null) {
                    app.getSharedPreferences("chat-colors-" + owner, MODE_PRIVATE).edit().clear().apply();
                    ThemeScreen.forget(app, owner);
                    StoryFeed.forget(app, owner);
                    app.getSharedPreferences("quick-emoji-" + owner, MODE_PRIVATE).edit().clear().apply();
                    app.getSharedPreferences(RecentSearches.preferencesName(owner), MODE_PRIVATE).edit().clear().apply();
                    String stickers = StickerRecents.preferencesName(owner);
                    if (stickers != null) app.getSharedPreferences(stickers, MODE_PRIVATE).edit().clear().apply();
                    ChatMedia.clearAvatars(app, owner);
                    StickerFiles.clear(app.getCacheDir());
                    StickerFiles.clear(app.getCacheDir(), "pictures");
                    SharedFileProvider.clear(app);
                    MediaFiles.in(app.getNoBackupFilesDir()).sweep();
                    new ChatAlerts(app, owner).clear();
                    app.getSharedPreferences(EmojiPicker.storeName(owner), MODE_PRIVATE).edit().clear().apply();
                    SharedPreferences.Editor forget = app.getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE).edit()
                            .remove(MessengerSyncService.cursorKey(owner)).remove(SyncRestart.KEY);
                    // The choice to send belongs to the account that is leaving; the next one starts afresh.
                    String sendKey = NativeSendSetting.key(owner);
                    if (sendKey != null) forget.remove(sendKey).remove(NativeSendSetting.activityKey(owner))
                            .remove(NativeE2eeText.triesKey(owner)).remove(RestoreHistory.askedKey(owner));
                    forget.apply();
                    if (!NativeChatDrafts.eraseStateFiles(dir, owner)) removal |= 16;
                    if (!new CallProfile(app.getDataDir(), app.getCacheDir(), dir).forget()) removal |= 16;
                    if (!NativeInbox.forgetEarlier(dir, owner)) removal |= 16;
                    try { NativeE2eeKey.discard(keyStore, owner); } catch (NativeSessionStore.StoreException e) { removal |= 16; }
                    store.clear(owner);
                }
                // The lock and the saving of photos are for all accounts of this phone, until the last one goes.
                if (Accounts.forget(dir, owner) == null) {
                    LockGate.forget(app);
                    SavePhotos.forget(app);
                }
                cleared = true;
            } catch (NativeSessionStore.StoreException | RuntimeException ignored) {
                // Said as a log-out that could not finish, to be tried again.
            } finally {
                signOutRemoval = NativeE2eeText.removal(removal);
                signOutCleared = cleared;
                MessengerSyncState.signingOut = false;
            }
        });
        signOutWatch.run();
    }

    /** One account logged out and another one is here: it opens. */
    private void openNext() {
        if (!signOutRemoval.isEmpty()) Toast.makeText(this, signOutRemoval, Toast.LENGTH_LONG).show();
        signOutCleared = null;
        signOutRemoval = "";
        signedOut = false;
        signInAttempted = false;
        accountId = turnedTo = null;
        detail.setText("");
        status.setText("Loading the saved session…");
        startService();
        MessengerSyncState.listen(news);
        news.run();
    }

    // ---- the accounts of this phone ------------------------------------------------------------------------

    /** How long messages on their way are waited for, and how long a new connection shows as such at most. */
    private static final long SENDING_MS = 5_000, CONNECTING_MS = 15_000;
    /** The one that is waited for before it opens, and the one whose session is not there yet. */
    private String turningTo, turnedTo;
    private boolean menuNext;
    private long turnedAt;

    private String turnRefused() { return CallBar.busy() ? AccountCarousel.IN_CALL : null; }

    /** Opens another account. The open one is left as it is, to be opened again. {@code refused} hears why not. */
    private void turnTo(String account, java.util.function.Consumer<String> refused) {
        if (turningTo != null || turnedTo != null || signedOut || MessengerSyncState.signingOut) return;
        turningTo = account;
        final long began = SystemClock.elapsedRealtime();
        new Runnable() {
            @Override public void run() {
                if (isDestroyed() || signedOut) { turningTo = null; return; }
                boolean sending = MessengerSyncState.get().sending || MediaSends.busy();
                String why = turnRefused();
                if (why == null && sending) {
                    if (SystemClock.elapsedRealtime() - began < SENDING_MS) { main.postDelayed(this, 100); return; }
                    why = "Wait until your messages are sent, then try again.";
                }
                turningTo = null;
                if (why == null && !Accounts.open(getNoBackupFilesDir(), account)) why = "Couldn’t load your login.";
                if (why != null) { refused.accept(why); return; }
                turnedTo = account;
                turned();
            }
        }.run();
    }

    /** The account that is open is another one now. Its chats take the place of these with its session. */
    private void turned() {
        turnedAt = requestedAt = SystemClock.elapsedRealtime();
        menuNext = inboxController != null && inboxController.menuTab();
        signInAttempted = false;
        BubbleActivity.forget();
        try { MessengerSyncService.renew(getApplicationContext()); }
        catch (RuntimeException e) {
            turnedTo = null;
            status.setText("The connection service could not start.");
        }
    }

    private void addAccount() {
        if (signedOut || MessengerSyncState.signingOut || turnRefused() != null) return;
        renewing = true;
        startActivityForResult(new Intent(this, WebSessionLoginActivity.class), SIGN_IN_REQUEST);
    }

    private final class PhoneAccounts implements AccountCarousel.Host {
        private final WebChatTools tools;
        PhoneAccounts(WebChatTools tools) { this.tools = tools; }
        @Override public java.util.List<Accounts.Account> all() { return Accounts.read(getNoBackupFilesDir()).all; }
        @Override public void picture(TextView view, String account) { tools.accountPicture(view, account); }
        @Override public String refusal() { return turnRefused(); }
        @Override public void turn(String account, java.util.function.Consumer<String> refused) { turnTo(account, refused); }
        @Override public void add() { addAccount(); }
        @Override public boolean connecting() {
            return turnedAt != 0 && SystemClock.elapsedRealtime() - turnedAt < CONNECTING_MS && !MessengerSyncState.get().live();
        }
    }

    /** Below a login that no longer works: the other accounts of this phone. */
    private void showOthers(boolean shown) {
        others.removeAllViews();
        if (!shown) return;
        Accounts here = Accounts.read(getNoBackupFilesDir());
        for (Accounts.Account one : here.all) if (one.slot != here.open)
            others.addView(action("Continue as " + (one.name.isEmpty() ? "another account" : one.name),
                    () -> turnTo(one.id, why -> Toast.makeText(this, why, Toast.LENGTH_LONG).show())));
    }

    /** Says how the sign-out stands, until it has ended. Also for a screen recreated during it. */
    private final Runnable signOutWatch = new Runnable() {
        @Override public void run() {
            if (isDestroyed()) return;
            Boolean cleared = signOutCleared;
            if (MessengerSyncState.signingOut || cleared == null) {
                status.setText("Logging out…");
                main.postDelayed(this, SIGN_OUT_CHECK_MS);
            } else {
                if (cleared && !Accounts.read(getNoBackupFilesDir()).all.isEmpty()) { openNext(); return; }
                loggedOut = cleared;
                status.setText(cleared ? "Logged out on this device." : "Log-out could not finish. Try again.");
                detail.setText(signOutRemoval);
                logOut.setVisibility(cleared ? View.GONE : View.VISIBLE);
            }
            if (settings != null) settings.refresh();
        }
    };

    /** Show the saved conversations. The session keeps syncing underneath while this is open. */
    private void showInbox() {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (inboxView != null || !snapshot.canOpenInbox(accountId) || MessengerSyncState.signingOut
                || signedOut || isFinishing() || isDestroyed()) return;
        if (gate.locked()) {
            reopenInbox = true;
            return;
        }
        openChatsWhenReady = false;
        reopenInbox = false;
        backToSettings = false;
        float density = getResources().getDisplayMetrics().density;
        inboxPath = new File(getNoBackupFilesDir(), "web-inbox-" + accountId + ".sqlite").getAbsolutePath();
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        FullScreen.paint(this, root, palette);
        root.setFitsSystemWindows(true);
        final String sending = accountId;
        sends = LaterSends.of(sending);
        NativeSendFlow.Sender sender = new NativeSessionSender(
                NativeSendSetting.of(getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE)), accountId,
                new File(inboxPath), worker, task -> main.post(task), sends)
                .keeping(now -> LaterSends.changed(sending, now));
        NativeInboxController controller = NativeInboxController.forReader(
                inboxPath, accountId, new NativeWebInbox.Reader(sender), null);
        // The initial page already includes these writes. Only later changes require a refresh.
        follow.from(snapshot);
        boolean resumed = pendingThread == null && retainedInbox != null && controller.restoreState(retainedInbox);
        retainedInbox = null;
        if (!resumed) controller.start();
        if (menuNext && pendingThread == null) controller.menuTab(true);
        menuNext = false;
        setContentView(root);
        inboxController = controller;
        final String owner = accountId, saved = inboxPath;
        chatTools = new WebChatTools(this, accountId, () -> new NativeSessionSender(
                NativeSendSetting.of(getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE)), owner,
                new File(saved), worker, task -> main.post(task), new NativeSendFlow.Tracking()));
        chatTools.settings = this::openSettings;
        chatTools.accounts = new PhoneAccounts(chatTools);
        chatTools.restore = this::openRestore;
        chatTools.screen = seen;
        inboxView = new NativeInboxView(this, root, controller, density, this::leaveChats, chatTools);
        chatTools.appearance = inboxView::refreshAppearance;
        chatTools.storiesChanged = inboxView::presenceChanged;
        MessageExpiry.watch(this, inboxPath, accountId);
        inboxView.setExpiry(MessageExpiry.VIEW);
        if (resumed) NativeInbox.Changes.publish(inboxPath, accountId);
        String details = retainedDetails;
        retainedDetails = null;
        // Before the viewer, which was on top of it.
        if (details != null && resumed) inboxView.openDetails(details);
        PhotoDraft photo = retainedPhoto;
        retainedPhoto = null;
        if (photo != null && resumed) chatTools.restorePhoto(photo);
        ViewerKept viewer = retainedViewer;
        retainedViewer = null;
        if (viewer == null) return;
        if (resumed) chatTools.restoreViewer(viewer);
        else viewer.release();
    }

    /** Opens the conversation a notification asked for, once the session is up, and clears its notification. */
    private void openPendingThread() {
        // Behind the lock the chat and its notification both wait.
        if (pendingThread == null || signedOut || gate.locked()) return;
        if (turningTo != null || turnedTo != null) return;
        if (pendingAccount != null && !pendingAccount.equals(accountId) && turnRefused() == null
                && Accounts.read(getNoBackupFilesDir()).of(pendingAccount) != null) {
            // It is of another account of this phone, which opens first.
            turnTo(pendingAccount, why -> { pendingThread = pendingReminder = null; Toast.makeText(this, why, Toast.LENGTH_LONG).show(); showInbox(); });
            return;
        }
        showInbox();
        if (inboxController == null) return;
        String thread = pendingThread;
        String message = pendingReminder;
        pendingThread = null;
        pendingReminder = null;
        if ((pendingAccount != null || message != null) && !accountId.equals(pendingAccount)) {
            // Another account's shortcut: only the chat list.
            detachInbox();
            retainedInbox = null;
            dropRetainedViewer();
            dropRetainedPhoto();
            showInbox();
            return;
        }
        closeSettings();
        chatTools.closeDetails();
        if (message == null) inboxView.openAtNewest(thread);
        else inboxController.openReminder(thread, message);
        MessageNotifier.cancelThread(getApplicationContext(), thread);
    }

    /** Shows the screen a link from outside named, over the chat list. */
    private void openPendingPlace() {
        if (pendingPlace == null || pendingThread != null || signedOut || gate.locked() || inboxView == null) return;
        String name = pendingPlace, find = pendingFind;
        pendingPlace = null;
        pendingFind = null;
        if (accountId == null || !accountId.equals(pendingAccount)) return;
        closeSettings();
        chatTools.closeDetails();
        chatTools.closeCompose();
        inboxView.showList(NativeInboxController.ThreadList.CHATS);
        if (name.equals(IncomingLink.Place.NEW.name())) inboxView.compose(find == null ? "" : find);
        else if (name.equals(IncomingLink.Place.REQUESTS.name()))
            inboxView.showList(NativeInboxController.ThreadList.REQUESTS);
        else if (name.equals(IncomingLink.Place.SETTINGS.name())) openSettings();
    }

    // Reading a conversation clears its notification, and its new messages stop notifying while it is open.
    private void trackOpenThread() {
        // Only a resumed screen is being looked at; a paused one leaves every conversation free to notify.
        if (!MessengerSyncState.watching(seen)) return;
        NativeInboxController.State state = inboxController == null ? null : inboxController.state();
        String thread = state == null ? null : state.selectedThreadId;
        MessengerSyncState.watch(seen, thread);
        if (thread != null && !thread.equals(announcedThread)) MessageNotifier.cancelThread(getApplicationContext(), thread);
        announcedThread = thread;
    }

    /** Back on the chat list leaves the app and keeps the list as it is. The page under it is Settings, Connection. */
    private void leaveChats() {
        if (!moveTaskToBack(true)) closeInbox();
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
        if (MessengerSyncState.watching(seen)) MessengerSyncState.watch(seen, null);
        announcedThread = null;
        if (!isDestroyed()) setContentView(statusRoot);
    }

    @Override public void onBackPressed() {
        if (inboxView != null) inboxView.back();
        else if (backToSettings) {
            backToSettings = false;
            showInbox();
            openSettings();
        } else super.onBackPressed();
    }

    private void publishIfChanged(MessengerSyncState.Snapshot snapshot) {
        if (inboxView != null && inboxPath != null) follow.follow(snapshot, inboxView, inboxPath, accountId);
    }

    @Override protected void onStart() {
        super.onStart();
        started = true;
        if (!signedOut) news.run();
        gate.start();
    }

    @Override protected void onStop() {
        started = false;
        gate.stop();
        super.onStop();
    }

    @Override protected void onResume() {
        super.onResume();
        MessengerSyncState.watch(seen, null);
        gate.resume();
        // Android may have ended the connection while the screen was away. One the person ended stays ended.
        if (!signedOut && !MessengerSyncState.signingOut && MessengerSyncState.get().phase == MessengerSyncState.Phase.IDLE
                && SyncRestartReceiver.wanted(this)) startService();
        // Someone who opens the app does not wait for the next try.
        MessengerSyncService.hurry();
        warnRestricted();
        // A pause can span several syncs. Re-read once when the screen returns.
        MessageExpiry.resumed();
        if (inboxView != null && inboxPath != null) NativeInbox.Changes.publish(inboxPath, accountId);
        // The day can have turned while the screen was away.
        if (inboxView != null) inboxView.refreshTimes();
        // Notifications may have been switched in Android's settings meanwhile.
        if (settings != null) settings.refresh();
        if (chatTools != null) chatTools.resumed();
        trackOpenThread();
    }

    // A bubble can be on the same chat: this screen writes its draft as it is left, and reads it as it returns.
    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (inboxView == null) return;
        if (focused) inboxView.reclaimDraft();
        else inboxView.keepDraft();
    }

    @Override protected void onPause() {
        if (inboxView != null) inboxView.pauseTyping();
        if (chatTools != null) chatTools.pause();
        // Home before the viewer is back closes it, as it would an open one.
        if (!isChangingConfigurations() && retainedViewer != null && !retainedViewer.leaving) dropRetainedViewer();
        // The service keeps running; it only notifies for a conversation again once this screen is not on it.
        MessengerSyncState.leave(seen);
        announcedThread = null;
        super.onPause();
    }

    @Override protected void onDestroy() {
        MessengerSyncState.unlisten(news);
        main.removeCallbacks(poll);
        main.removeCallbacks(signOutWatch);
        gate.destroy();
        if (logOutQuestion != null) logOutQuestion.dismiss();
        if (activeQuestion != null) activeQuestion.dismiss();
        // Taken down with the window; the saved state already says whether it comes back.
        closeSettings();
        if (!isChangingConfigurations()) {
            dropRetainedViewer();
            dropRetainedPhoto();
        }
        if (inboxView != null) { inboxView.dispose(); inboxView = null; inboxController = null; }
        MessengerSyncState.leave(seen);
        worker.shutdown();
        activeWorker.shutdown();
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
                    ? "Facebook ended this session. Log in again to go on." : "The connection closed."); break;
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
    }

    private static String explain(String error) {
        switch (error) {
            case "logged_out": return "Facebook ended this session. Log in again to go on.";
            case "checkpoint": return "Facebook wants you to confirm this sign-in. Complete the check on facebook.com, then log in again.";
            case "account_mismatch": return "Facebook returned a different account than the saved session.";
            case "invalid_session": return "The saved session is incomplete. Log in again to go on.";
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
