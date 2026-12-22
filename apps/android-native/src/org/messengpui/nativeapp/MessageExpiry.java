package org.messengpui.nativeapp;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import java.io.File;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.Objects;
import java.util.Set;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;

/** Removes disappearing messages while the process lives, with one timer for the earliest deadline.
 * No alarm or wake lock: a read removes whatever came due before it answers, so a sleeping or
 * stopped process shows nothing late. Unverified live. */
final class MessageExpiry {
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final ThreadPoolExecutor WORKER = new ThreadPoolExecutor(1, 1, 10, TimeUnit.SECONDS,
            new LinkedBlockingQueue<Runnable>(), task -> {
                Thread thread = new Thread(task, "messenger-expiry");
                thread.setDaemon(true);
                return thread;
            });
    static { WORKER.allowCoreThreadTimeOut(true); }

    // Two names for one action: rescheduling the timer must not drop a queued look.
    private static final Runnable LOOK = () -> look();
    private static final Runnable TIMER = () -> look();
    private static final Runnable SAVED = () -> MAIN.post(LOOK);
    /** Caches of decoded pictures, dropped when something is removed. Main thread. */
    private static final Set<Runnable> FORGETTERS = new LinkedHashSet<>();

    // Main-thread state.
    private static Context app;
    private static String path, account, thread, line;
    private static NativeInbox.Changes changes;
    private static Runnable lineChanged;
    private static boolean looking, again;
    private static volatile long next;

    private MessageExpiry() {}

    /** The header line and "seen here" of the chat on screen. */
    static final NativeInboxView.Expiry VIEW = new NativeInboxView.Expiry() {
        @Override public void show(String chat, Runnable changed) {
            lineChanged = changed;
            if (Objects.equals(chat, thread)) return;
            thread = chat;
            line = null;
            if (chat != null) look();
        }

        @Override public String line(String chat) { return Objects.equals(chat, thread) ? line : null; }

        @Override public void seen(String chat, String messageId) {
            final String inbox = path, owner = account;
            if (inbox == null) return;
            WORKER.execute(() -> {
                try {
                    if (NativeExpiry.seenNative(inbox, owner, chat, messageId)) MAIN.post(LOOK);
                } catch (RuntimeException | LinkageError unavailable) { /* Seen again next time. */ }
            });
        }
    };

    /** Looks after this account's inbox, and looks now. Any thread. */
    static void watch(Context context, String inbox, String owner) {
        Context application = context.getApplicationContext();
        MAIN.post(() -> {
            app = application;
            if (!inbox.equals(path) || !owner.equals(account)) {
                if (changes != null) changes.remove(SAVED);
                path = inbox;
                account = owner;
                next = 0;
                line = null;
                changes = NativeInbox.Changes.observe(inbox, owner, SAVED);
            }
            look();
        });
    }

    /** The screen is back: the timer does not run while the phone sleeps. */
    static void resumed() { MAIN.post(LOOK); }

    static void onRemoved(Runnable forget) { FORGETTERS.add(forget); }
    static void offRemoved(Runnable forget) { FORGETTERS.remove(forget); }

    private static void look() {
        if (path == null) return;
        if (looking) {
            again = true;
            return;
        }
        looking = true;
        final String inbox = path, owner = account, chat = thread;
        final Context context = app;
        final long handle = MessengerSyncState.get().handle;
        WORKER.execute(() -> {
            long swept = -1, setting = -1;
            boolean gone = false;
            try {
                swept = NativeExpiry.sweepNative(handle, inbox, owner);
                if (chat != null) setting = NativeExpiry.settingNative(inbox, owner, chat);
                gone = swept < 0 && !new File(inbox).exists();
                // A copy handed to another app could be one of the removed files.
                if (ExpiryRules.removed(swept)) SharedFileProvider.clear(context);
            } catch (RuntimeException | LinkageError unavailable) { /* Reads still hide what is due. */ }
            final long result = swept, stated = setting;
            final boolean signedOut = gone;
            MAIN.post(() -> looked(inbox, owner, chat, result, stated, signedOut));
        });
    }

    private static void looked(String inbox, String owner, String chat, long swept, long setting, boolean signedOut) {
        looking = false;
        if (inbox.equals(path) && owner.equals(account)) {
            next = signedOut ? 0 : ExpiryRules.next(swept, next);
            MAIN.removeCallbacks(TIMER);
            long delay = ExpiryRules.delayMs(next, System.currentTimeMillis(), swept < 0);
            if (delay >= 0) MAIN.postDelayed(TIMER, delay);
            if (ExpiryRules.removed(swept)) {
                for (Runnable forget : new ArrayList<>(FORGETTERS)) forget.run();
                // Redraws an open chat. The sweep this starts in turn finds nothing.
                NativeInbox.Changes.publish(inbox, owner);
            }
            if (Objects.equals(chat, thread)) {
                String stated = ExpiryRules.line(setting);
                if (!Objects.equals(stated, line)) {
                    line = stated;
                    if (lineChanged != null) lineChanged.run();
                }
            }
        }
        if (again) {
            again = false;
            look();
        }
    }
}
