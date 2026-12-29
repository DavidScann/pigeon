package org.messengpui.nativeapp;

import android.app.Notification;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.ServiceInfo;
import android.net.ConnectivityManager;
import android.net.Network;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.IBinder;
import android.os.Looper;
import android.os.SystemClock;
import java.io.File;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONObject;

/**
 * Owns the native web session so it keeps receiving while no screen is open.
 *
 * <p>It runs as a foreground service ({@code remoteMessaging} on Android 14 and later) until the person
 * taps Disconnect on its notification or signs out. A worker thread starts the saved session, mirrors
 * its content-free status into {@link MessengerSyncState}, reconnects after a transient loss, and posts
 * a notification for each new message from someone else (see {@link NotificationPlanner}).
 */
public final class MessengerSyncService extends Service {
    static final String ACTION_DISCONNECT = "org.messengpui.nativeapp.DISCONNECT";
    static final String ACTION_DISMISS_CALL = "org.messengpui.nativeapp.DISMISS_CALL";
    /** With {@link #ACTION_DISMISS_CALL}: it only stops ringing here, and the caller isn't told. */
    static final String EXTRA_QUIET = "quiet";
    static final String ACTION_JOINED_CALL = "org.messengpui.nativeapp.JOINED_CALL";
    static final String PREFERENCES = "message_notifications";
    private static final long TICK_SENDING_MS = 500, TICK_WATCHED_MS = 1_000, TICK_BACKGROUND_MS = 3_000, SAFETY_POLL_MS = 15_000, WHOLE_TURN_MS = 1_000;
    private static final long RETRY_FIRST_MS = 2_000, RETRY_MAX_MS = 300_000, RETRY_WATCHED_MS = 8_000, RETRY_SENDING_MS = 30_000, LASTING_MS = 60_000, STOP_GRACE_MS = 3_000;
    /** New messages are read this many at a time, and so many times in one look; the next look goes on. */
    private static final int QUERY_LIMIT = 50, QUERY_PAGES = 10;

    private final Handler main = new Handler(Looper.getMainLooper());
    private HandlerThread thread;
    private volatile Handler worker;
    private boolean begun;
    private volatile boolean stopped;
    private volatile long handle;
    /** Held while a session is taken up or shown, and while the service ends: no session outlives it. */
    private final Object running = new Object();

    // Worker-thread state.
    /** What the lasting notification says. A start that finds the service running shows it again. */
    private volatile String lastText = "";
    private String account, inboxPath, lastSignature = "", lastReplyGate = "";
    /** Whether notifications were allowed at the last refresh: a post made before the person
     *  allowed them was dropped, so the first refresh after they do posts again. */
    private boolean notificationsAllowed;
    private final CallPlanner calls = new CallPlanner();
    private static volatile CallPlanner activeCalls;
    private boolean keyUnavailable, everLive, announcedPermanent;
    private NotificationPlanner planner;
    private ReactionNews reactions;
    private ChatAlerts alerts;
    private long lastQuery, liveAt, lostAt, backoff = RETRY_FIRST_MS;

    /** Starts the service, or reaches the one that runs. Call it from a visible activity. */
    static void start(Context context) {
        MessengerSyncState.requested();
        context.startForegroundService(new Intent(context, MessengerSyncService.class));
    }

    /** Whether a lost connection waits to be tried again, and whether the person asked not to wait. */
    private static volatile boolean waiting, hurried;

    /** Tries a lost connection again at the next tick. False when none is waiting. Repeats add nothing. */
    static boolean hurry() {
        if (!waiting || MessengerSyncState.signingOut) return false;
        hurried = true;
        MessengerSyncState.nudge();
        return true;
    }

    /** Whether a newer record, or that of another account, waits to take the place of the session that runs. */
    private static volatile boolean renewed;

    /** The person logged in again, or opened another account: the session starts over from the record that is open now. */
    static void renew(Context context) {
        renewed = true;
        start(context);
        MessengerSyncState.nudge();
    }

    /** The phone's network came back or changed. What waits for its turn goes now, from the shortest wait again. */
    private final ConnectivityManager.NetworkCallback network = new ConnectivityManager.NetworkCallback() {
        @Override public void onAvailable(Network now) {
            networkCame = true;
            hurry();
        }
    };
    private volatile boolean networkCame;
    private boolean hearsNetwork;

    /** Ends the session and the notification. */
    static void stop(Context context) {
        context.stopService(new Intent(context, MessengerSyncService.class));
    }

    @Override public void onCreate() {
        super.onCreate();
        MessageNotifier.ensureChannels(this);
        activeCalls = calls;
        MessengerSyncState.nudge = nudged;
        try {
            getSystemService(ConnectivityManager.class).registerDefaultNetworkCallback(network);
            hearsNetwork = true;
        } catch (RuntimeException ignored) { /* A lost connection is then tried again at its turns only. */ }
    }

    @Override public IBinder onBind(Intent intent) { return null; }

    /** The person tapped "Open Messenger" on the ringing notification: that call is not missed. */
    static boolean callHandled(Context context, String token) {
        CallPlanner planner = activeCalls;
        if (planner == null || token == null || MessengerSyncState.signingOut) return false;
        synchronized (planner) {
            if (activeCalls != planner || !planner.handled(token)) return false;
            MessageNotifier.cancelCall(context);
            return true;
        }
    }

    /** The call answered here that was last said to be over. */
    private String callOver = "";

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        boolean joined = intent != null && ACTION_JOINED_CALL.equals(intent.getAction());
        if (joined || intent != null && ACTION_DISMISS_CALL.equals(intent.getAction())) {
            // From the notification's own action or the call screen. The service is already running.
            String token = intent.getStringExtra(CallOpenActivity.EXTRA_TOKEN);
            if (!joined && !intent.getBooleanExtra(EXTRA_QUIET, false)) CallRingingService.decline(this);
            callHandled(this, token);
            long handle = MessengerSyncState.get().handle;
            if (joined && token != null && handle != 0) NativeWebSession.joinedCallNative(handle, token);
            else {
                if (token != null && handle != 0 && !intent.getBooleanExtra(EXTRA_QUIET, false)) NativeWebSession.declinedCallNative(handle, token);
                CallActivity.ringOver(this, token);
            }
            if (!begun) { stopSelf(startId); return START_NOT_STICKY; }
            return START_STICKY;
        }
        if (intent != null && ACTION_DISCONNECT.equals(intent.getAction())) {
            // The person chose to stop: a restart must not bring it back.
            SyncRestart.clear(SyncRestartReceiver.store(preferences()));
            stopSelf();
            return START_NOT_STICKY;
        }
        // Promptly, whatever else happens: the system gives a few seconds after startForegroundService.
        if (!enterForeground(MessageNotifier.sync(this, lastText.isEmpty() ? "Connecting…" : lastText))) {
            MessengerSyncState.set(MessengerSyncState.IDLE);
            stopSelf();
            return START_NOT_STICKY;
        }
        if (!begun) {
            begun = true;
            thread = new HandlerThread("messenger-sync");
            thread.start();
            worker = new Handler(thread.getLooper());
            worker.post(this::boot);
        }
        return START_STICKY;
    }

    private boolean enterForeground(Notification notification) {
        try {
            if (Build.VERSION.SDK_INT >= 34) {
                startForeground(MessageNotifier.SYNC_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_REMOTE_MESSAGING);
            } else {
                // Before Android 14 there is no type to give; the manifest's type is not used there.
                startForeground(MessageNotifier.SYNC_ID, notification);
            }
            return true;
        } catch (RuntimeException e) {
            // The system refused a start from the background, or the permission is missing.
            return false;
        }
    }

    @Override public void onDestroy() {
        long session;
        synchronized (running) {
            stopped = true;
            session = handle;
            handle = 0;
        }
        if (hearsNetwork) {
            hearsNetwork = false;
            getSystemService(ConnectivityManager.class).unregisterNetworkCallback(network);
        }
        synchronized (calls) {
            if (activeCalls == calls) {
                activeCalls = null;
                MessageNotifier.cancelCall(this);
            }
        }
        if (MessengerSyncState.nudge == nudged) MessengerSyncState.nudge = () -> { };
        if (worker != null) worker.removeCallbacksAndMessages(null);
        NotificationReplies.abandon(this, MessengerSyncState.get().account);
        if (session != 0) NativeWebSession.stopNative(session);
        if (thread != null) thread.quitSafely();
        // A start that found no session or a broken one keeps saying so; the screen shows it.
        MessengerSyncState.Snapshot last = MessengerSyncState.get();
        if (last.phase == MessengerSyncState.Phase.RUNNING || last.phase == MessengerSyncState.Phase.STARTING)
            MessengerSyncState.set(MessengerSyncState.IDLE);
        super.onDestroy();
    }

    // ---- worker thread -------------------------------------------------------------------------

    private void boot() {
        if (!startSession()) return;
        tick();
    }

    /** Opens the saved record and starts the native session. False after it ended the service. */
    private boolean startSession() {
        if (stopped) return false;
        renewed = false;
        long startedAtMs = System.currentTimeMillis();
        final Context app = getApplicationContext();
        File dir = getNoBackupFilesDir();
        final int slot = Accounts.read(dir).open;
        NativeSessionStore store = NativeSessionStore.forWebSession(app, slot);
        long started = 0;
        String owner = null;
        boolean missing = false, failed = false, keyFailed = false;
        try (NativeSessionStore.Candidate candidate = store.readCandidate()) {
            if (candidate == null) {
                missing = true;
            } else {
                owner = candidate.accountId();
                byte[] bytes = candidate.takeBytes();
                byte[] e2eeKey = null;
                try {
                    // Its own Keystore namespace. If the key cannot be opened the encrypted client stays off.
                    try { e2eeKey = NativeE2eeKey.loadOrCreate(NativeSessionStore.forE2eeDeviceKey(app, slot), owner); }
                    catch (NativeSessionStore.StoreException e) { keyFailed = true; }
                    // The account is a validated decimal ID, so it is safe in a file name.
                    File inbox = new File(dir, "web-inbox-" + owner + ".sqlite");
                    inboxPath = inbox.getAbsolutePath();
                    // Sending starts as the person last left the switch for this account, on until they turn it off.
                    boolean allowSend = NativeSendSetting.allowed(NativeSendSetting.of(preferences()), owner);
                    started = NativeWebSession.startNative(bytes, inboxPath, allowSend, e2eeKey);
                    if (started != 0) NativeWebSession.setActivityNative(started,
                            NativeSendSetting.sharesActivity(NativeSendSetting.of(preferences()), owner));
                } finally {
                    Arrays.fill(bytes, (byte) 0);
                    if (e2eeKey != null) Arrays.fill(e2eeKey, (byte) 0);
                }
                failed = started == 0;
            }
        } catch (NativeSessionStore.StoreException e) {
            failed = true;
        }
        if (stopped) {
            if (started != 0) NativeWebSession.stopNative(started);
            return false;
        }
        if (missing || failed) {
            MessageNotifier.cancelAllMessages(this);
            MessengerSyncState.set(new MessengerSyncState.Snapshot(
                    missing ? MessengerSyncState.Phase.NO_SESSION : MessengerSyncState.Phase.BROKEN, 0, owner, null, keyFailed));
            main.post(this::stopSelf);
            return false;
        }
        Accounts.add(dir, owner, slot, false);
        if (!owner.equals(account)) {
            // Another account was opened: what the one before had among the notifications goes.
            if (account != null) MessageNotifier.cancelAllMessages(this);
            alerts = new ChatAlerts(this,owner);
            final String who = owner;
            alerts.accountMute(thread -> inboxPath != null && NativeChatManager.mutedNative(inboxPath, who, thread));
            MessageNotifier.bind(this, owner);
            NotificationPlanner.Cursor saved = storedCursor(owner);
            planner = new NotificationPlanner(owner, startedAtMs, saved);
            reactions = new ReactionNews(startedAtMs);
            // Even a first session with no incoming messages needs a position to resume from.
            if (!planner.cursor().equals(saved) && !MessengerSyncState.signingOut)
                saveCursor(owner, planner.cursor());
        }
        account = owner;
        if (!MessengerSyncState.signingOut) SyncRestart.want(SyncRestartReceiver.store(preferences()), owner);
        keyUnavailable = keyFailed;
        boolean late;
        synchronized (running) {
            late = stopped;
            if (!late) {
                handle = started;
                MessengerSyncState.set(new MessengerSyncState.Snapshot(MessengerSyncState.Phase.RUNNING, started,
                        owner, null, keyFailed));
            }
        }
        if (late) {
            NativeWebSession.stopNative(started);
            return false;
        }
        hear(started);
        LaterSends.begin(this, owner);
        return true;
    }

    /** How long a second piece of news waits for others right behind the first, as while chats sync. */
    private static final long NEWS_APART_MS = 120, NEWS_ALONE_MS = 25;

    /**
     * The session wakes this thread when something changed, so that a message shows and notifies when it comes and
     * not at the next turn. The turns still cover what only time changes. It ends with its session.
     */
    private void hear(long session) {
        Thread listener = new Thread(() -> {
            long seen = 0, before = 0;
            while (!stopped && handle == session) {
                long count = NativeWebSession.awaitNewsNative(session, seen, 60_000);
                if (count < 0) return;
                if (count == seen) continue;
                seen = count;
                nudged.run();
                long now = SystemClock.elapsedRealtime();
                SystemClock.sleep(now - before < 2 * NEWS_APART_MS ? NEWS_APART_MS : NEWS_ALONE_MS);
                before = now;
            }
        }, "messenger-news");
        listener.setDaemon(true);
        listener.start();
    }

    private final Runnable turn = this::tick;
    private final Runnable nudged = () -> {
        Handler to = worker;
        if (to == null || stopped) return;
        to.removeCallbacks(turn);
        to.post(turn);
    };
    /** What the last whole turn saw, and when it ran. */
    private String seen;
    private long wholeAt;

    private void later(MessengerSyncState.Snapshot snapshot) {
        worker.removeCallbacks(turn);
        worker.postDelayed(turn, snapshot.sending ? TICK_SENDING_MS
                : MessengerSyncState.watched() ? TICK_WATCHED_MS : TICK_BACKGROUND_MS);
    }

    private void tick() {
        if (stopped || handle == 0) return;
        if (renewed && !MessengerSyncState.signingOut) {
            backoff = RETRY_FIRST_MS;
            reconnect();
            return;
        }
        String status = NativeWebSession.statusNative(handle);
        // Most looks between two seconds find nothing new, and cost no more than this.
        MessengerSyncState.Snapshot last = MessengerSyncState.get();
        if (status != null && status.equals(seen) && last.handle == handle && !hurried
                && SystemClock.elapsedRealtime() - wholeAt < WHOLE_TURN_MS) {
            later(last);
            return;
        }
        seen = status;
        wholeAt = SystemClock.elapsedRealtime();
        MessengerSyncState.Snapshot snapshot = new MessengerSyncState.Snapshot(
                MessengerSyncState.Phase.RUNNING, handle, account, status, keyUnavailable);
        synchronized (running) {
            if (stopped) return;
            MessengerSyncState.set(snapshot);
        }
        refreshNotification(status);
        NotificationReplies.tick();
        long now = SystemClock.elapsedRealtime();
        // A change in whether replies can be sent is shown on the notifications without waiting.
        String replyGate = NotificationReplies.gate(this, account);
        if (!replyGate.equals(lastReplyGate)) {
            lastReplyGate = replyGate;
            lastQuery = now - SAFETY_POLL_MS;
        }
        String signature = snapshot.inboxSignature;
        // New messages move the saved counts; the periodic read also covers anything the counts miss.
        if (!signature.equals(lastSignature) || now - lastQuery >= SAFETY_POLL_MS) {
            if (updateMessages()) {
                lastSignature = signature;
                lastQuery = now;
            }
        }
        if (reconnectDue(status, now)) {
            reconnect();
            return;
        }
        registerOnce(status);
        later(snapshot);
    }

    /**
     * Encrypted chats are part of the app, so a new login registers this phone for them by itself. Tried a few
     * times for each login at most, and never again once it worked: a phone that is then removed from the
     * account's devices stays removed until the person logs in again, which the shared code sees by itself,
     * or asks on the Connection page.
     */
    private void registerOnce(String status) {
        if (keyUnavailable || MessengerSyncState.signingOut) return;
        String phase = "";
        try {
            JSONObject sealed = new JSONObject(status).optJSONObject("e2ee");
            if (sealed != null) phase = sealed.optString("phase");
        } catch (Exception ignored) { }
        String key = NativeE2eeText.triesKey(account);
        int tries = preferences().getInt(key, 0);
        if (phase.equals("online")) {
            if (tries < NativeE2eeText.MAX_TRIES)
                preferences().edit().putInt(key, NativeE2eeText.MAX_TRIES).apply();
        } else if (NativeE2eeText.registers(phase, tries) && triedOn != handle) {
            triedOn = handle;
            preferences().edit().putInt(key, tries + 1).apply();
            NativeWebSession.registerE2eeNative(handle);
        }
    }

    private long triedOn;
    /** A call that only shows while another is under way here. */
    private CallPlanner.Ring waits;

    private void refreshNotification(String status) {
        String phase = "", error = "";
        boolean permanent = false;
        try {
            JSONObject s = new JSONObject(status);
            phase = s.optString("phase");
            error = s.optString("error");
            permanent = s.optBoolean("permanent");
            JSONObject encrypted = s.optJSONObject("e2ee");
            if (!stopped) callsStep(encrypted);
        } catch (Exception ignored) { }
        String text;
        if (phase.equals("live") || phase.equals("syncing")) { everLive = true; text = "Connected to Messenger"; }
        else if (needsPerson(phase, permanent)) text = "Sign in again to keep receiving messages";
        else if (phase.equals("failed") && error.equals("storage")) text = "Messages can't be saved on this phone. Trying again…";
        else text = everLive ? "Reconnecting…" : "Connecting…";
        NotificationManager manager = getSystemService(NotificationManager.class);
        boolean allowed = manager != null && manager.areNotificationsEnabled();
        boolean newlyAllowed = allowed && !notificationsAllowed;
        notificationsAllowed = allowed;
        if (!text.equals(lastText) || newlyAllowed) {
            lastText = text;
            MessageNotifier.updateSync(this, text);
        }
    }

    /** Rings, refreshes, takes down or reports a missed call, as {@link CallPlanner} decides. */
    private void callsStep(JSONObject encrypted) {
        boolean online = encrypted != null && "online".equals(encrypted.optString("phase"));
        long until = encrypted == null ? 0 : encrypted.optLong("call_until_ms");
        if (MessengerSyncState.signingOut) until = 0;
        CallPlanner.Snapshot snapshot = new CallPlanner.Snapshot(
                until == 0 || encrypted == null ? null : encrypted.optString("call_token"), until,
                encrypted != null && encrypted.optBoolean("video_call"),
                encrypted == null || encrypted.isNull("call_thread") ? null : encrypted.optString("call_thread", null),
                online || MessengerSyncState.signingOut,
                encrypted == null ? null : encrypted.optString("last_call_token", null),
                encrypted != null && encrypted.optBoolean("last_call_answered"),
                encrypted == null ? 0 : encrypted.optLong("last_call_at_ms"),
                encrypted != null && encrypted.optBoolean("last_video_call"));
        String over = encrypted == null ? "" : encrypted.optString("call_over");
        if (!over.equals(callOver)) {
            callOver = over;
            if (!over.isEmpty()) CallActivity.callOver(this, over);
        }
        CallPlanner.Step step = calls.plan(snapshot, System.currentTimeMillis());
        // The call that kept this one from ringing is over: now it can be answered.
        if (waits != null && !calls.ringing(waits.token)) waits = null;
        if (waits != null && step.idle() && !CallService.busy(this)) {
            MessageNotifier.cancelCall(this);
            step.ring = waits;
        }
        if (step.idle()) return;
        if (step.cancel) {
            MessageNotifier.cancelCall(this);
            CallActivity.ringOver(this, step.over);
        }
        if (step.missed != null && !MessengerSyncState.signingOut) {
            String[] named = lookup(step.missed.thread);
            if (!stopped && !MessengerSyncState.signingOut)
                MessageNotifier.missed(this, step.missed, shownCaller(named[1]));
        }
        if (step.ring != null) {
            String[] named = lookup(step.ring.thread);
            synchronized (calls) {
                if (!stopped && !MessengerSyncState.signingOut && calls.ringing(step.ring.token))
                    waits = MessageNotifier.ring(this, step.ring, shownCaller(named[1]), named[0], named[2] == null ? null : account, GROUP.equals(named[2])) ? step.ring : null;
            }
        }
    }

    /** With app lock on, hidden previews take the caller's name out of call notifications too. */
    private String shownCaller(String title) {
        return LockGate.on(this) && !new ChatAlerts(this, account).previews() ? null : title;
    }

    private static final String GROUP = "group";

    /** {peer, title, "encrypted", {@link #GROUP} for an ordinary group, which is the peer then, or null} of the conversation, or nulls. Read from the saved inbox, used at once, never kept. */
    private String[] lookup(String thread) {
        String[] none = {null, null, null};
        if (thread == null || inboxPath == null || account == null) return none;
        try {
            JSONObject target = new JSONObject(NativeCalls.targetNative(inboxPath, account, thread));
            if (!target.optBoolean("ok")) return none;
            if (target.isNull("peer") && CallParty.goes(ChatManageFlow.Chat.parse(NativeChatManager.infoNative(inboxPath, account, thread)), false)) {
                String name = NativeInbox.chatHeadingNative(inboxPath, account, thread);
                return new String[]{thread, thread.equals(name) ? null : name, GROUP};
            }
            return new String[]{target.isNull("peer") ? null : target.optString("peer"),
                    target.isNull("title") ? null : target.optString("title"), target.optBoolean("encrypted") ? "encrypted" : null};
        } catch (Exception | LinkageError unreadable) {
            return none;
        }
    }

    /** Signed out, a check on the account, or another account: the session says so. Waiting can fix the rest. */
    private static boolean needsPerson(String phase, boolean permanent) {
        return permanent && (phase.equals("disconnected") || phase.equals("failed"));
    }

    /** True once a transient loss has lasted past its backoff. A permanent one, or a sign-out, never reconnects. */
    private boolean reconnectDue(String status, long now) {
        String phase = "";
        boolean permanent = false;
        try {
            JSONObject s = new JSONObject(status);
            phase = s.optString("phase");
            permanent = s.optBoolean("permanent");
        } catch (Exception ignored) { }
        boolean lost = !permanent && (phase.equals("disconnected") || phase.equals("failed"));
        if (networkCame) { networkCame = false; backoff = RETRY_FIRST_MS; lostAt = 0; }
        // One that is closed again right away waits longer each time.
        if (!phase.equals("live")) liveAt = 0;
        else if (liveAt == 0) liveAt = now;
        if (liveAt != 0 && now - liveAt >= LASTING_MS) backoff = RETRY_FIRST_MS;
        waiting = lost && !MessengerSyncState.signingOut;
        if (!waiting) { if (!lost) lostAt = 0; hurried = false; return false; }
        if (lostAt == 0) lostAt = now;
        // Someone who looks at the app, or a message that is to go, does not wait as long as an idle phone does.
        long most = MessengerSyncState.watched() ? RETRY_WATCHED_MS : LaterSends.any() ? RETRY_SENDING_MS : RETRY_MAX_MS;
        return hurried || now >= lostAt + Math.min(backoff, most);
    }

    /** Ends the lost session and opens a fresh one after the encrypted client has had time to stop. */
    private void reconnect() {
        long old = handle;
        handle = 0;
        lostAt = 0;
        waiting = hurried = false;
        backoff = Math.min(backoff * 2, RETRY_MAX_MS);
        if (old != 0) NativeWebSession.stopNative(old);
        MessageNotifier.regate(this, account, alerts, java.util.Collections.<String>emptySet());
        MessengerSyncState.set(new MessengerSyncState.Snapshot(MessengerSyncState.Phase.STARTING, 0, account, null, keyUnavailable));
        lastSignature = "";
        worker.postDelayed(() -> { if (!MessengerSyncState.signingOut && startSession()) tick(); }, STOP_GRACE_MS);
    }

    /** Keep a failed read retryable at the next service tick. The notification
     * cursor advances only after a complete response under one privacy setting. */
    private boolean updateMessages() {
        if (planner == null || inboxPath == null || stopped || MessengerSyncState.signingOut) return false;
        // Saved rows changed, or the safety poll: remove what is due and set the timer for what is next.
        MessageExpiry.watch(getApplicationContext(), inboxPath, account);
        ActiveNotices.Snapshot snapshot = MessageNotifier.snapshot(this);
        String[] ids = snapshot == null ? new String[0] : snapshot.ids().toArray(new String[0]);
        boolean previews = alerts.previews();
        long head = planner.cursor().row, since = planner.sinceMs(System.currentTimeMillis());
        List<NotificationPlanner.Notice> kept = new ArrayList<>(), found = new ArrayList<>();
        try {
            for (int page = 0; page < QUERY_PAGES; page++) {
                JSONObject reply = new JSONObject(NativeNotify.snapshotNative(inboxPath, account,
                        page == 0 ? ids : new String[0], head, since, QUERY_LIMIT, previews));
                if (!reply.optBoolean("ok")) return false;
                if (page == 0) kept = parseRows(reply.getJSONArray("active"));
                List<NotificationPlanner.Notice> more = parseRows(reply.getJSONArray("messages"));
                found.addAll(more);
                head = reply.getLong("head");
                if (more.size() < QUERY_LIMIT) break;
            }
        } catch (Exception malformed) { return false; }
        if (stopped || MessengerSyncState.signingOut || previews != alerts.previews()) return false;
        if (snapshot != null) MessageNotifier.refresh(this, account, alerts, snapshot, kept);
        if (stopped || MessengerSyncState.signingOut) return false;
        java.util.Set<String> tracked = MessageNotifier.tracked();
        if (!tracked.isEmpty()) MessageNotifier.regate(this, account, alerts,
                NotificationReplies.offered(this, account, alerts, tracked));
        // Before posting, so a new chat's notification finds its conversation shortcut.
        ChatShortcuts.refresh(this, account);
        NotificationPlanner.Plan plan = planner.plan(found, head);
        if (!plan.notices.isEmpty() && MessageNotifier.allowed(this)) {
            for (List<NotificationPlanner.Notice> conversation : plan.conversations()) {
                if (stopped || MessengerSyncState.signingOut) return false;
                String thread = conversation.get(0).threadId;
                if (!MessengerSyncState.open(thread))
                    MessageNotifier.post(this, account, alerts, conversation,
                            NotificationReplies.offered(this, account, alerts, thread));
            }
        }
        if (plan.persist != null && !stopped && !MessengerSyncState.signingOut) saveCursor(account, plan.persist);
        announceReactions();
        return true;
    }

    /**
     * Reactions to the person's own messages: taken back where they no longer stand, then the new
     * ones added. With names hidden none is looked at, and a later look starts over. A failed read
     * leaves what is shown as it is.
     */
    private void announceReactions() {
        if (reactions == null || stopped || MessengerSyncState.signingOut) return;
        if (!alerts.previews()) {
            reactions.forget();
            return;
        }
        long now = System.currentTimeMillis();
        long[] posted = MessageNotifier.reactionNumbers();
        long head;
        java.util.Set<Long> standing = new java.util.HashSet<>();
        List<ReactionNews.Row> rows = new ArrayList<>();
        try {
            JSONObject reply = new JSONObject(NativeNotify.reactionsNative(inboxPath, account, reactions.after(),
                    reactions.since(now), posted));
            if (!reply.optBoolean("ok")) return;
            head = reply.getLong("head");
            JSONArray still = reply.getJSONArray("standing");
            for (int i = 0; i < still.length(); i++) standing.add(still.getLong(i));
            JSONArray found = reply.getJSONArray("reactions");
            for (int i = 0; i < found.length(); i++) {
                JSONObject row = found.getJSONObject(i);
                rows.add(new ReactionNews.Row(row.getLong("seq"), row.getString("message_id"),
                        row.getString("thread_id"), row.getString("sender_id"), row.getString("emoji"),
                        row.getLong("timestamp_ms"), row.optInt("kind", NativeInbox.KIND_TEXT),
                        row.isNull("title") ? null : row.optString("title"),
                        row.isNull("sender_name") ? null : row.optString("sender_name")));
            }
        } catch (Exception malformed) { return; }
        if (stopped || MessengerSyncState.signingOut || !alerts.previews()) return;
        if (posted.length > 0) MessageNotifier.unreact(this, account, alerts, posted, standing);
        List<ReactionNews.Row> fresh = reactions.fresh(head, rows, now);
        if (fresh.isEmpty() || !MessageNotifier.allowed(this)) return;
        for (ReactionNews.Row row : fresh) {
            if (stopped || MessengerSyncState.signingOut) return;
            if (!MessengerSyncState.open(row.threadId))
                MessageNotifier.react(this, account, alerts, row.seq, row.notice(),
                        NotificationReplies.offered(this, account, alerts, row.threadId));
        }
    }

    private static List<NotificationPlanner.Notice> parseRows(JSONArray rows) throws org.json.JSONException {
        List<NotificationPlanner.Notice> found = new ArrayList<>(rows.length());
        for (int i = 0; i < rows.length(); i++) {
            JSONObject row = rows.getJSONObject(i);
            String body = NativeInbox.Message.noticeText(row.optInt("kind", NativeInbox.KIND_TEXT),
                    row.isNull("body") ? null : row.optString("body"));
            found.add(new NotificationPlanner.Notice(row.getString("id"), row.getString("thread_id"),
                    row.getString("sender_id"), body, row.getLong("timestamp_ms"),
                    row.isNull("title") ? null : row.optString("title"),
                    row.isNull("sender_name") ? null : row.optString("sender_name"), row.optLong("expires_ms"),
                    row.optBoolean("for_viewer")));
        }
        return found;
    }

    private SharedPreferences preferences() { return getSharedPreferences(PREFERENCES, MODE_PRIVATE); }

    private NotificationPlanner.Cursor storedCursor(String owner) {
        return NotificationPlanner.Cursor.parse(preferences().getString(cursorKey(owner), null));
    }

    private void saveCursor(String owner, NotificationPlanner.Cursor cursor) {
        preferences().edit().putString(cursorKey(owner), cursor.encode()).apply();
    }

    static String cursorKey(String owner) { return "cursor." + owner; }
}
