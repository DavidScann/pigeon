package org.messengpui.nativeapp;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import java.io.File;
import java.util.Arrays;
import java.util.HashMap;
import java.util.Map;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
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
        /** {@link #update} with the draft's mentions; null writes none. */
        default String[] update(int route, String thread, String text, String reply, String mentions) {
            return update(route, thread, text, reply);
        }
        default String[] previews(int[] routes, String[] threads) { return null; }
    }

    // Only pending visible row callbacks and a small page of excerpts. Invalidate
    // all screens at the start of a write, before an older read can be delivered.
    private static long revision;
    private long cacheVersion, listGeneration;
    private boolean scheduled, retired;
    private final Map<String, String> cache = new LinkedHashMap<String, String>(32, 0.75f, true) {
        private static final long serialVersionUID = 1L;
        @Override protected boolean removeEldestEntry(Map.Entry<String, String> oldest) { return size() > 100; }
    };
    private static final class Row {
        final String thread;
        final int route;
        final Consumer<String> done;
        Row(String thread, int route, Consumer<String> done) { this.thread = thread; this.route = route; this.done = done; }
    }
    private final Map<String, Row> waiting = new LinkedHashMap<>();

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
        return new Files() {
            private String[] withKey(java.util.function.BiFunction<String,byte[],String[]> work) {
                // Only an existing key. No key provisioning or long-lived Java key cache.
                try (NativeSessionStore.Candidate candidate = NativeSessionStore.forE2eeDeviceKey(app, account).readCandidate(account)) {
                    if (candidate == null) return null;
                    byte[] key = candidate.takeBytes();
                    try { return work.apply(app.getNoBackupFilesDir().getAbsolutePath(), key); }
                    finally { Arrays.fill(key, (byte)0); }
                } catch (NativeSessionStore.StoreException failure) { return null; }
            }

            public String[] update(int route, String thread, String text, String reply) {
                return update(route, thread, text, reply, null);
            }

            @Override public String[] update(int route, String thread, String text, String reply, String mentions) {
                return withKey((dir,key) -> NativeWebSession.draftNative(dir, account, key, route, thread, text, reply, mentions));
            }

            public String[] previews(int[] routes, String[] threads) {
                return withKey((dir,key) -> {
                    String[] results = new String[threads.length];
                    for (int i = 0; i < threads.length; i++) {
                        results[i] = NativeWebSession.draftPreviewNative(dir, account, key, routes[i], threads[i]);
                    }
                    return results;
                });
            }
        };
    }

    /** Under this name in place of a chat's: no chat's ID has letters. */
    private static final String OUTBOX = "outbox";

    /** Reads the texts that wait to be sent, or with {@code texts} replaces them. The answer is on the main thread. */
    static void outbox(Context app, String account, String texts, Consumer<String> done) {
        long began = epoch;
        Files files = storage(app, account);
        WORKER.execute(() -> {
            String[] saved = null;
            synchronized (FILES) {
                if (began == epoch && !MessengerSyncState.signingOut) {
                    try { saved = files.update(NativeWebSession.SEND_PLAIN, OUTBOX, texts, null); }
                    catch (RuntimeException | LinkageError unavailable) { /* They wait in memory only. */ }
                }
            }
            String found = saved == null || saved.length == 0 ? null : saved[0];
            new Handler(Looper.getMainLooper()).post(() -> done.accept(found));
        });
    }

    @Override public void preview(boolean encrypted, String thread, Consumer<String> done) {
        if (retired || opened != epoch || MessengerSyncState.signingOut) return;
        if (cacheVersion != revision) { cache.clear(); cacheVersion = revision; }
        int route = encrypted ? NativeWebSession.SEND_ENCRYPTED : NativeWebSession.SEND_PLAIN;
        String key = route + ":" + thread;
        if (cache.containsKey(key)) { done.accept(cache.get(key)); return; }
        waiting.put(key, new Row(thread, route, done));
        if (waiting.size() > 32) waiting.remove(waiting.keySet().iterator().next());
        if (!scheduled) {
            scheduled = true;
            main.execute(this::loadBatch);
        }
    }

    // One keystore read for consecutive row bindings, and at most one batch in flight.
    private void loadBatch() {
        if (retired || opened != epoch || MessengerSyncState.signingOut || waiting.isEmpty()) {
            scheduled = false;
            waiting.clear();
            return;
        }
        long version = revision;
        long generation = listGeneration;
        List<Row> rows = new ArrayList<>(waiting.values());
        waiting.clear();
        worker.execute(() -> {
            String[] threads = new String[rows.size()];
            int[] routes = new int[rows.size()];
            for (int i=0; i<rows.size(); ++i) {
                threads[i] = rows.get(i).thread;
                routes[i] = rows.get(i).route;
            }
            String[] results = null;
            synchronized (FILES) {
                if (opened == epoch && !MessengerSyncState.signingOut) {
                    try { results = files.previews(routes, threads); }
                    catch (RuntimeException | LinkageError ignored) { }
                }
            }
            final String[] values = results;
            main.execute(() -> {
                if (!retired && generation == listGeneration && version == revision && opened == epoch && !MessengerSyncState.signingOut
                        && values != null && values.length == rows.size()) {
                    for (int i=0; i<rows.size(); ++i) {
                        cache.put(routes[i]+":"+threads[i], values[i]);
                        rows.get(i).done.accept(values[i]);
                    }
                }
                if (waiting.isEmpty()) scheduled = false;
                else loadBatch();
            });
        });
    }

    @Override public void invalidatePreviews() {
        ++listGeneration;
        waiting.clear();
        cache.clear();
    }

    void dispose() {
        retired = true;
        invalidatePreviews();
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

    /**
     * Changes a chat's saved draft from exactly {@code from} to {@code to}, for text typed outside the chat.
     * A chat open on screen keeps its own text, and so does a draft that quotes a message or says anything
     * else. Any thread; the answer comes on the main thread.
     */
    void swap(Kind kind, String thread, String from, String to, Consumer<Boolean> done) {
        int route = kind == Kind.PLAIN ? NativeWebSession.SEND_PLAIN : NativeWebSession.SEND_ENCRYPTED;
        main.execute(() -> {
            if (!kind.sends() || opened != epoch || MessengerSyncState.signingOut
                    || OWNERS.containsKey(account + ":" + route + ":" + thread)) {
                done.accept(false);
                return;
            }
            ++revision;
            // A chat opened from now on reads its draft behind this.
            worker.execute(() -> {
                boolean changed = false;
                synchronized (FILES) {
                    if (opened == epoch && !MessengerSyncState.signingOut) {
                        try {
                            String[] saved = files.update(route, thread, null, null);
                            changed = saved != null && saved.length >= 3 && from.equals(saved[0]) && saved[1] == null
                                    && (saved.length == 3 || saved[3] == null || saved[3].isEmpty())
                                    && files.update(route, thread, to, null) != null;
                        } catch (RuntimeException | LinkageError failed) { /* Not changed. */ }
                    }
                }
                final boolean answer = changed;
                main.execute(() -> done.accept(answer));
            });
        });
    }

    public Slot open(Kind kind, String thread) {
        int route = kind == Kind.PLAIN ? NativeWebSession.SEND_PLAIN : NativeWebSession.SEND_ENCRYPTED;
        String key = account + ":" + route + ":" + thread;
        Object owner = new Object();
        if (opened == epoch && kind != Kind.READ_ONLY && !MessengerSyncState.signingOut) OWNERS.put(key, owner);
        return new Slot() {
            public boolean current() {
                return opened == epoch && !MessengerSyncState.signingOut && OWNERS.get(key) == owner;
            }

            public void close() { OWNERS.remove(key, owner); }

            public void read(Consumer<Draft> done) {
                submit(null, null, null, result -> {
                    if (result == null || result.length < 3 || result[0] == null) { done.accept(null); return; }
                    NativeInboxCompose.Reply quote = result[1] == null ? null :
                            new NativeInboxCompose.Reply(result[1], "", result[2] == null ? "Original message" : result[2]);
                    done.accept(new Draft(result[0], quote,
                            result.length > 3 && result[3] != null ? result[3] : ""));
                });
            }

            public void write(Draft draft, Consumer<Boolean> done) {
                if (current()) ++revision;
                submit(draft.text, NativeInboxCompose.Reply.id(draft.quote),
                        draft.mentions.isEmpty() ? null : draft.mentions, result -> done.accept(result != null));
            }

            private void submit(String text, String reply, String mentions, Consumer<String[]> done) {
                if (!current()) { done.accept(null); return; }
                // A write accepted before close still runs. A new screen's read is behind it.
                worker.execute(() -> {
                    String[] result = null;
                    synchronized (FILES) {
                        if (opened == epoch && !MessengerSyncState.signingOut) {
                            try { result = files.update(route, thread, text, reply, mentions); }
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
