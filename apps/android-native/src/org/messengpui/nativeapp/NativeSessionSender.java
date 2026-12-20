package org.messengpui.nativeapp;

import java.io.File;
import java.util.concurrent.Executor;
import java.util.function.Consumer;
import java.util.HashMap;
import java.util.Map;

/**
 * Connects the send bar to the running web session: the saved switch, the one JNI call (plain or encrypted, by the thread's kind) that queues a
 * send, and the content-free status the sync service already mirrors into {@link MessengerSyncState}.
 *
 * <p>It never retries. {@link #send} makes exactly one native call per press, and {@link #outcome}
 * only reads.
 */
final class NativeSessionSender implements NativeSendFlow.Sender {
    private final NativeSendSetting.Store store;
    private final String account, inboxPath;
    private final Executor worker, main;
    /** The session handle the one request in flight was made on; a different handle means a new session. */
    private long sentOn;
    /** Which send path each checked thread uses; touched on the main thread only. */
    private final Map<String, Integer> kinds = new HashMap<>();

    /**
     * @param worker runs the inbox read behind {@link #checkThread}
     * @param main runs the answer on the main thread
     */
    NativeSessionSender(NativeSendSetting.Store store, String account, File inbox, Executor worker, Executor main) {
        this.store = store;
        this.account = account;
        this.inboxPath = inbox.getAbsolutePath();
        this.worker = worker;
        this.main = main;
    }

    @Override public boolean allowed() {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        return NativeSendSetting.allowed(store, account) && snapshot.phase == MessengerSyncState.Phase.RUNNING
                && snapshot.handle != 0 && !MessengerSyncState.signingOut;
    }

    @Override public void checkThread(final String threadId, final Consumer<Boolean> done) {
        try {
            worker.execute(() -> {
                int kind;
                try { kind = NativeWebSession.sendKindNative(inboxPath, account, threadId); }
                catch (RuntimeException | UnsatisfiedLinkError e) { kind = NativeWebSession.SEND_READ_ONLY; }
                final int answer = kind;
                try {
                    main.execute(() -> {
                        kinds.put(threadId, answer);
                        done.accept(answer == NativeWebSession.SEND_PLAIN || answer == NativeWebSession.SEND_E2EE_ONE_TO_ONE);
                    });
                } catch (RuntimeException ignored) { }
            });
        } catch (RuntimeException e) {
            // A worker that is shutting down: the screen is closing, so no bar.
        }
    }

    @Override public long send(String threadId, String text) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (!allowed()) return 0;
        Integer kind = kinds.get(threadId);
        long request;
        if (kind != null && kind == NativeWebSession.SEND_E2EE_ONE_TO_ONE) {
            request = NativeWebSession.sendE2eeTextNative(snapshot.handle, threadId, text);
        } else if (kind != null && kind == NativeWebSession.SEND_PLAIN) {
            long key;
            try { key = Long.parseLong(threadId); } catch (NumberFormatException e) { return 0; }
            if (key <= 0) return 0;
            request = NativeWebSession.sendTextNative(snapshot.handle, key, text);
        } else {
            return 0;
        }
        if (request != 0) sentOn = snapshot.handle;
        return request;
    }

    @Override public NativeSendFlow.Outcome outcome(long request) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (snapshot.status == null || snapshot.handle != sentOn) return null;
        return find(snapshot.status, request);
    }

    @Override public boolean live() {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        return snapshot.phase == MessengerSyncState.Phase.RUNNING && snapshot.handle != 0 && snapshot.handle == sentOn;
    }

    /** Reads one request's state out of a status JSON; null when the status does not list it (yet). */
    static NativeSendFlow.Outcome find(String statusJson, long request) { return NativeSendStatus.find(statusJson, request); }
}
