package org.messengpui.nativeapp;

import java.io.File;
import java.util.concurrent.Executor;
import java.util.function.Consumer;
import org.json.JSONArray;
import org.json.JSONObject;

/**
 * Connects the send bar to the running web session: the saved switch, the one JNI call that queues a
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
                boolean yes;
                try { yes = NativeWebSession.isE2eeOneToOneNative(inboxPath, account, threadId); }
                catch (RuntimeException | UnsatisfiedLinkError e) { yes = false; }
                final boolean answer = yes;
                try { main.execute(() -> done.accept(answer)); } catch (RuntimeException ignored) { }
            });
        } catch (RuntimeException e) {
            // A worker that is shutting down: the screen is closing, so no bar.
        }
    }

    @Override public long send(String threadId, String text) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (!allowed()) return 0;
        long request = NativeWebSession.sendE2eeTextNative(snapshot.handle, threadId, text);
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
    static NativeSendFlow.Outcome find(String statusJson, long request) {
        try {
            JSONObject e2ee = new JSONObject(statusJson).optJSONObject("e2ee");
            JSONArray sends = e2ee == null ? null : e2ee.optJSONArray("sends");
            if (sends == null) return null;
            for (int i = 0; i < sends.length(); i++) {
                JSONObject entry = sends.optJSONObject(i);
                if (entry == null || entry.optLong("request") != request) continue;
                String reason = entry.isNull("reason") ? null : entry.optString("reason");
                return new NativeSendFlow.Outcome(entry.optString("state"), reason, entry.isNull("code") ? 0 : entry.optLong("code"));
            }
        } catch (Exception e) {
            // An unreadable status says nothing about the request.
        }
        return null;
    }
}
