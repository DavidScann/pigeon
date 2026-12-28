package org.messengpui.nativeapp;

import android.app.KeyguardManager;
import android.content.Context;
import android.content.SharedPreferences;
import android.os.Build;
import java.io.File;
import java.util.Collection;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;

/**
 * Binds {@link ReplyOutbox} to the running session and the notifications, on one thread of its own.
 * Also answers which chats may offer Reply.
 */
final class NotificationReplies {
    private static final ExecutorService THREAD = Executors.newSingleThreadExecutor(
            task -> new Thread(task, "messenger-reply"));
    private static final Set<String> RUNNING = ConcurrentHashMap.newKeySet();
    private static final String CLAIMS = "notification_replies";
    private static final long DRAFT_WAIT_MS = 2_000;
    private static ReplyLedger ledger;
    /** Reply thread only. */
    private static ReplyOutbox outbox;
    private static volatile boolean busy;

    private NotificationReplies() {}

    static synchronized ReplyLedger ledger(Context context) {
        if (ledger == null) {
            SharedPreferences saved = context.getApplicationContext()
                    .getSharedPreferences(CLAIMS, Context.MODE_PRIVATE);
            ledger = new ReplyLedger(new ReplyLedger.Store() {
                @Override public Map<String,String> read() {
                    Map<String,String> all = new HashMap<>();
                    for (Map.Entry<String,?> entry : saved.getAll().entrySet())
                        if (entry.getValue() instanceof String) all.put(entry.getKey(), (String) entry.getValue());
                    return all;
                }
                @Override public boolean write(String key, String value, Collection<String> remove) {
                    SharedPreferences.Editor editor = saved.edit().putString(key, value);
                    for (String old : remove) editor.remove(old);
                    // Committed, not applied: it has to outlive this process before anything is sent.
                    return editor.commit();
                }
            });
        }
        return ledger;
    }

    static Set<String> running() { return RUNNING; }

    static void reply(Context app, String token, String account, String thread, String text, Runnable done) {
        THREAD.execute(() -> {
            try {
                MessageNotifier.replyUsed(thread, token);
                outbox(app).submit(token, account, thread, text);
                busy = outbox.busy();
            } finally {
                done.run();
            }
        });
    }

    /** As {@link #reply}, for Like. */
    static void like(Context app, String token, String account, String thread, String message, Runnable done) {
        THREAD.execute(() -> {
            try {
                MessageNotifier.replyUsed(thread, token);
                outbox(app).like(token, account, thread, message, MessageActionReceiver.LIKE_TEXT);
                busy = outbox.busy();
            } finally {
                done.run();
            }
        });
    }

    /** Tells the running session this chat was read, then clears its notification. The session
     * applies the same gates as for a chat read on screen. */
    static void markRead(Context app, String account, String thread, String message, Runnable done) {
        THREAD.execute(() -> {
            try {
                MessengerSyncState.Snapshot session = MessengerSyncState.get();
                String inbox = inboxPath(app, account);
                if (message != null && live(session, account)) NativeWebSession.viewed(inbox, account, thread, message, session);
                // Without a connection it is read on this device, as when the chat is opened then.
                else if (message != null && !MessengerSyncState.signingOut
                        && NativeWebSession.viewedLocallyNative(inbox, account, thread, message)) NativeInbox.Changes.publish(inbox, account);
                if (NativeWebSession.openedNative(inbox, account, thread)) NativeInbox.Changes.publish(inbox, account);
            } finally {
                MessageNotifier.cancelMessages(app, thread);
                done.run();
            }
        });
    }

    /** Called on each service tick. */
    static void tick() {
        if (busy) THREAD.execute(() -> {
            if (outbox == null) return;
            outbox.tick();
            busy = outbox.busy();
        });
    }

    /** The session is ending: replies still waiting are unknown, and no chat offers Reply until a
     * session can send again. */
    static void abandon(Context context, String account) {
        Context app = context.getApplicationContext();
        THREAD.execute(() -> {
            if (outbox != null) outbox.abandon();
            busy = false;
            if (account != null) MessageNotifier.regate(app, account, new ChatAlerts(app, account),
                    Collections.<String>emptySet());
        });
    }

    static void signedOut(Context context) {
        Context app = context.getApplicationContext();
        THREAD.execute(() -> {
            if (outbox != null) outbox.forget();
            busy = false;
            app.getSharedPreferences(CLAIMS, Context.MODE_PRIVATE).edit().clear().apply();
        });
    }

    static boolean locked(Context context) {
        KeyguardManager keyguard = context.getSystemService(KeyguardManager.class);
        return keyguard == null || keyguard.isDeviceLocked();
    }

    static boolean offered(Context context, String account, ChatAlerts alerts, String thread) {
        return offered(context, account, alerts, Collections.singleton(thread)).contains(thread);
    }

    /** Which of these chats may offer Reply now. Reads the inbox, so call it off the main thread.
     * Without a session, with sending off or with previews hidden it reads nothing. */
    static Set<String> offered(Context context, String account, ChatAlerts alerts, Iterable<String> threads) {
        Set<String> result = new HashSet<>();
        MessengerSyncState.Snapshot session = MessengerSyncState.get();
        boolean allow = NativeSendSetting.allowed(NativeSendSetting.of(preferences(context)), account);
        boolean previews = alerts.previews(), locked = locked(context);
        if (!live(session, account) || !allow || !previews
                || !ReplyOutbox.protectedReply(Build.VERSION.SDK_INT, locked)) return result;
        String inboxPath = inboxPath(context, account);
        for (String thread : threads) {
            try {
                NativeSendFlow.Kind route =
                        NativeSessionSender.kind(NativeWebSession.sendKindNative(inboxPath, account, thread));
                if (ReplyOutbox.offered(allow, previews, Build.VERSION.SDK_INT, locked, route, session.canSend(route),
                        route == NativeSendFlow.Kind.PLAIN && leftGroup(inboxPath, account, thread))) result.add(thread);
            } catch (RuntimeException | LinkageError unavailable) {
                // Unreadable: no Reply.
            }
        }
        return result;
    }

    /** What {@link #offered} depends on besides the saved inbox. */
    static String gate(Context context, String account) {
        MessengerSyncState.Snapshot session = MessengerSyncState.get();
        boolean allow = NativeSendSetting.allowed(NativeSendSetting.of(preferences(context)), account);
        boolean previews;
        try { previews = new ChatAlerts(context, account).previews(); }
        catch (IllegalArgumentException invalid) { previews = false; }
        return "" + allow + previews + ReplyOutbox.protectedReply(Build.VERSION.SDK_INT, locked(context))
                + session.canSend(NativeSendFlow.Kind.PLAIN)
                + session.canSend(NativeSendFlow.Kind.ENCRYPTED);
    }

    private static boolean live(MessengerSyncState.Snapshot session, String account) {
        return session.phase == MessengerSyncState.Phase.RUNNING && session.handle != 0
                && account.equals(session.account) && !MessengerSyncState.signingOut;
    }

    static boolean leftGroup(String inboxPath, String account, String thread) {
        ChatManageFlow.Chat chat = ChatManageFlow.Chat.parse(
                NativeChatManager.infoNative(inboxPath, account, thread));
        return chat != null && chat.plain() && chat.kind == 2 && chat.listed && !chat.member;
    }

    private static SharedPreferences preferences(Context context) {
        return context.getSharedPreferences(MessengerSyncService.PREFERENCES, Context.MODE_PRIVATE);
    }

    private static String inboxPath(Context context, String account) {
        return new File(context.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getAbsolutePath();
    }

    /** Reply thread only. */
    private static ReplyOutbox outbox(Context app) {
        if (outbox != null) return outbox;
        outbox = new ReplyOutbox(ledger(app), new ReplyOutbox.Port() {
            @Override public NativeSendFlow.Sender sender(String account) {
                if (!live(MessengerSyncState.get(), account)) return null;
                // Answered on this thread: the checks run before the send is attempted.
                return new NativeSessionSender(NativeSendSetting.of(preferences(app)), account,
                        new File(inboxPath(app, account)), Runnable::run, Runnable::run, new NativeSendFlow.Tracking());
            }
            @Override public boolean previews(String account) { return new ChatAlerts(app, account).previews(); }
            @Override public boolean protectedNow() {
                return ReplyOutbox.protectedReply(Build.VERSION.SDK_INT, locked(app));
            }
            @Override public boolean appLock() { return LockGate.on(app); }
            @Override public boolean leftGroup(String account, String thread) {
                return NotificationReplies.leftGroup(inboxPath(app, account), account, thread);
            }
            @Override public boolean draft(String account, String thread, String from, String to) {
                NativeSendFlow.Kind kind = NativeSessionSender.kind(
                        NativeWebSession.sendKindNative(inboxPath(app, account), account, thread));
                if (!kind.sends()) return false;
                boolean[] changed = {false};
                CountDownLatch answered = new CountDownLatch(1);
                new NativeChatDrafts(app, account).swap(kind, thread, from, to, result -> {
                    changed[0] = result;
                    answered.countDown();
                });
                // The main thread never waits for this one. Without an answer the notification claims no draft.
                try { return answered.await(DRAFT_WAIT_MS, TimeUnit.MILLISECONDS) && changed[0]; }
                catch (InterruptedException stopped) { Thread.currentThread().interrupt(); return false; }
            }
            @Override public void show(String account, String thread, String token, ReplyOutbox.Result result,
                    String text) {
                MessageNotifier.reply(app, account, thread, token, result, text);
            }
            @Override public void repeated(String account, String thread) {
                MessageNotifier.restate(app, account, thread);
            }
            @Override public long now() { return android.os.SystemClock.elapsedRealtime(); }
        }, RUNNING);
        return outbox;
    }
}
