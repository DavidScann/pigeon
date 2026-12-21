package org.messengpui.nativeapp;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import java.io.File;
import java.util.Arrays;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.Executor;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;
import org.messengpui.nativeapp.NativeSendFlow.Kind;

/** One ordered worker across activity recreation. No View, Activity or text in the ownership map. */
final class NativeChatDrafts implements ChatDrafts {
    private static final Executor WORKER = new ThreadPoolExecutor(0, 1, 10, TimeUnit.SECONDS,
            new LinkedBlockingQueue<>(), task -> new Thread(task, "chat-drafts"));
    private static final Map<String, Object> OWNERS = new HashMap<>(); // main thread
    private static final Object FILES = new Object(); // worker and sign-out only
    private static volatile long epoch;
    private final long opened = epoch;
    private final String account;
    private final Executor main, worker;
    private final Files files;

    interface Files {
        String[] update(int route, String thread, String text, String reply);
    }

    NativeChatDrafts(Context context, String account) {
        this(account, WORKER, new Handler(Looper.getMainLooper())::post, storage(context.getApplicationContext(), account));
    }

    NativeChatDrafts(String account, Executor worker, Executor main, Files files) {
        this.account = account;
        this.worker = worker;
        this.main = main;
        this.files = files;
    }

    private static Files storage(Context app, String account) {
        return (route, thread, text, reply) -> {
            // Use only an existing key. Reconnecting or signing out must never cause a draft
            // save to provision another device key. Do not retain it in a field or callback.
            try (NativeSessionStore.Candidate candidate = NativeSessionStore.forE2eeDeviceKey(app).readCandidate(account)) {
                if (candidate == null) return null;
                byte[] key = candidate.takeBytes();
                try {
                    return NativeWebSession.draftNative(app.getNoBackupFilesDir().getAbsolutePath(), account, key,
                            route, thread, text, reply);
                } finally { Arrays.fill(key, (byte)0); }
            } catch (NativeSessionStore.StoreException failure) { return null; }
        };
    }

    /** Called on the UI thread before sign-out starts. A stopped worker cannot recreate a draft. */
    static void signingOut() {
        ++epoch;
        OWNERS.clear();
    }

    /** Run off the UI thread. Wait out a write that crossed the sign-out boundary. */
    static boolean eraseStateFiles(File directory, String account) {
        synchronized (FILES) { return NativeE2eeKey.eraseStateFiles(directory, account); }
    }

    public Slot open(Kind kind, String thread) {
        int route = kind == Kind.PLAIN ? NativeWebSession.SEND_PLAIN : NativeWebSession.SEND_E2EE_ONE_TO_ONE;
        String key = account + ":" + route + ":" + thread;
        Object owner = new Object();
        if (opened == epoch && kind != Kind.READ_ONLY && !MessengerSyncState.signingOut) OWNERS.put(key, owner);
        return new Slot() {
            public boolean current() {
                return opened == epoch && !MessengerSyncState.signingOut && OWNERS.get(key) == owner;
            }

            public void close() { OWNERS.remove(key, owner); }

            public void read(Consumer<Draft> done) {
                submit(null, null, result -> {
                    if (result == null || result.length != 3 || result[0] == null) { done.accept(null); return; }
                    NativeInboxCompose.Reply quote = result[1] == null ? null :
                            new NativeInboxCompose.Reply(result[1], "", result[2] == null ? "Original message" : result[2]);
                    done.accept(new Draft(result[0], quote));
                });
            }

            public void write(Draft draft, Consumer<Boolean> done) {
                submit(draft.text, NativeInboxCompose.Reply.id(draft.quote), result -> done.accept(result != null));
            }

            private void submit(String text, String reply, Consumer<String[]> done) {
                if (!current()) { done.accept(null); return; }
                // A write accepted before close still runs. A new screen's read is behind it.
                worker.execute(() -> {
                    String[] result = null;
                    synchronized (FILES) {
                        if (opened == epoch && !MessengerSyncState.signingOut) {
                            try { result = files.update(route, thread, text, reply); }
                            catch (RuntimeException | LinkageError failed) { /* report storage failure */ }
                        }
                    }
                    final String[] answer = result;
                    main.execute(() -> done.accept(current() ? answer : null));
                });
            }
        };
    }
}
