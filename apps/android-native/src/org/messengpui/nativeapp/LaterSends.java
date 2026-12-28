package org.messengpui.nativeapp;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * Messages that wait for a connection, for as long as they do: with their chat closed, with no screen open, and
 * over an end of the app. The texts are kept sealed beside the drafts, and go when the account logs out. All of it
 * runs on the main thread but the file.
 */
final class LaterSends {
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    /** What an account's chat screens share, so that a screen opened anew finds what an earlier one left. */
    private static final Map<String, NativeSendFlow.Tracking> SHARED = new LinkedHashMap<>();
    /** Everything with something still to go, and who sees to it. */
    private static final Map<NativeSendFlow.Tracking, NativeSendFlow> GOING = new LinkedHashMap<>();
    private static final Map<NativeSendFlow.Tracking, String> OWNERS = new LinkedHashMap<>();
    /** Whose file is being read or was, and whose was: only then may it be written. */
    private static final Set<String> ASKED = new HashSet<>(), READ = new HashSet<>();
    private static final Map<String, String> WRITTEN = new LinkedHashMap<>();
    private static Context app;
    private static volatile boolean waiting;
    private static boolean scheduled;

    private LaterSends() { }

    /** Whether anything waits, so that a connection is worth looking for sooner. */
    static boolean any() { return waiting; }

    static NativeSendFlow.Tracking of(String account) {
        return SHARED.computeIfAbsent(account, new_ -> new NativeSendFlow.Tracking());
    }

    /** The session of this account runs: what an earlier end of the app left goes on. Any thread. */
    static void begin(Context context, String account) {
        Context process = context.getApplicationContext();
        MAIN.post(() -> {
            if (app == null) {
                app = process;
                MessengerSyncState.listen(() -> { if (waiting) { MAIN.removeCallbacks(TURN); MAIN.post(TURN); } });
            }
            if (MessengerSyncState.signingOut || !ASKED.add(account)) return;
            NativeChatDrafts.outbox(process, account, null, saved -> {
                if (MessengerSyncState.signingOut || !ASKED.contains(account)) return;
                List<NativeSendFlow.Saved> texts = SavedSends.decode(saved);
                READ.add(account);
                // Something can have been sent while this was read.
                if (texts.isEmpty()) { save(account); return; }
                NativeSendFlow.Tracking tracked = of(account);
                tracked.restore(texts);
                changed(account, tracked);
                turn();
            });
        });
    }

    /** What {@code tracked} holds may have changed. */
    static void changed(String account, NativeSendFlow.Tracking tracked) {
        if (MessengerSyncState.signingOut || app == null) return;
        OWNERS.put(tracked, account);
        if (tracked.busy() && !GOING.containsKey(tracked)) GOING.put(tracked, new NativeSendFlow(sender(account, tracked), null));
        waiting = !GOING.isEmpty();
        schedule();
        save(account);
    }

    /** One that needs no screen. */
    private static NativeSessionSender sender(String account, NativeSendFlow.Tracking tracked) {
        return new NativeSessionSender(NativeSendSetting.of(app.getSharedPreferences(MessengerSyncService.PREFERENCES,
                Context.MODE_PRIVATE)), account, new java.io.File(app.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite"),
                Runnable::run, Runnable::run, tracked).keeping(now -> changed(account, now));
    }

    private static final Runnable TURN = LaterSends::turn;

    private static void turn() {
        scheduled = false;
        if (MessengerSyncState.signingOut) return;
        for (Map.Entry<NativeSendFlow.Tracking, NativeSendFlow> one : new ArrayList<>(GOING.entrySet())) {
            one.getValue().refresh();
            if (!one.getKey().busy()) GOING.remove(one.getKey());
        }
        waiting = !GOING.isEmpty();
        schedule();
    }

    /** For what failed with a connection there, of which no news will come. */
    private static void schedule() {
        if (scheduled) return;
        long next = -1;
        for (NativeSendFlow flow : GOING.values()) {
            long one = flow.nextTry();
            if (one >= 0) next = next < 0 ? one : Math.min(next, one);
        }
        // At least a second: what is due while there is no connection waits for news of one.
        if (next >= 0) scheduled = MAIN.postDelayed(TURN, Math.max(next, 1000));
    }

    /** The account logs out: nothing of it is sent or written any more. Its file goes with the drafts. */
    static void forget() {
        SHARED.clear();
        GOING.clear();
        OWNERS.clear();
        ASKED.clear();
        READ.clear();
        WRITTEN.clear();
        waiting = false;
    }

    private static void save(String account) {
        // Not before what is there was read: it would be lost.
        if (!READ.contains(account)) return;
        List<NativeSendFlow.Saved> texts = new ArrayList<>();
        for (Map.Entry<NativeSendFlow.Tracking, String> one : OWNERS.entrySet())
            if (one.getValue().equals(account)) texts.addAll(one.getKey().texts());
        OWNERS.keySet().removeIf(tracked -> !tracked.busy() && tracked.texts().isEmpty() && !SHARED.containsValue(tracked));
        String now = SavedSends.encode(texts);
        if (now.equals(WRITTEN.getOrDefault(account, ""))) return;
        WRITTEN.put(account, now);
        NativeChatDrafts.outbox(app, account, now, done -> { });
    }
}
