package org.messengpui.nativeapp;

import org.json.JSONObject;

/**
 * What the sync service tells the screen, kept in one process-wide place. The service writes it, the
 * status screen reads it. It holds one immutable {@link Snapshot} and a few flags, never a view or a
 * context, so nothing here can leak an activity.
 */
final class MessengerSyncState {
    enum Phase {
        /** The service is not running (never started, disconnected from its notification, or signed out). */
        IDLE,
        /** The service was asked to start and is opening the saved session. */
        STARTING,
        /** A native session exists and {@link Snapshot#status} is its latest content-free status JSON. */
        RUNNING,
        /** No session is saved; the person must sign in. The service has stopped. */
        NO_SESSION,
        /** The saved session could not be read; sign out, then sign in again. The service has stopped. */
        BROKEN
    }

    static final class Snapshot {
        final Phase phase;
        /** The native session handle, 0 unless RUNNING. */
        final long handle;
        /** The signed-in account ID once known. */
        final String account;
        /** Latest status JSON, or null before the first poll. */
        final String status;
        /** Computed once by the service worker and reused on the UI thread. */
        final String inboxSignature;
        /** True when this phone's key for encrypted chats could not be opened. */
        final boolean e2eeKeyUnavailable;

        Snapshot(Phase phase, long handle, String account, String status, boolean e2eeKeyUnavailable) {
            this.phase = phase;
            this.handle = handle;
            this.account = account;
            this.status = status;
            this.inboxSignature = status == null ? "" : signature(status);
            this.e2eeKeyUnavailable = e2eeKeyUnavailable;
        }
    }

    static final Snapshot IDLE = new Snapshot(Phase.IDLE, 0, null, null, false);

    private static volatile Snapshot current = IDLE;
    /** True while the status screen is resumed; the service polls faster and skips notifying for what is open. */
    static volatile boolean watched;
    /** The conversation the inbox shows right now, or null. Its messages do not notify. */
    static volatile String openThread;
    /** Set by the screen while it signs out, so the service does not reconnect underneath it. */
    static volatile boolean signingOut;

    private MessengerSyncState() {}

    static Snapshot get() { return current; }

    static void set(Snapshot next) { current = next; }

    /** The screen asked for the service: show "loading" until the service reports in. No-op when it already has. */
    static void requested() {
        if (current.phase != Phase.RUNNING && current.phase != Phase.STARTING) current = new Snapshot(Phase.STARTING, 0, null, null, false);
    }

    /** Changes whenever the saved counts move, so a listener knows to re-read the inbox. */
    static String signature(String snapshot) {
        try {
            JSONObject s = new JSONObject(snapshot);
            JSONObject e = s.optJSONObject("e2ee");
            return s.optLong("threads") + ":" + s.optLong("encrypted_threads") + ":" + s.optLong("messages") + ":" + s.optLong("changes")
                    + ":" + (e == null ? 0 : e.optLong("saved")) + ":" + (e == null ? 0 : e.optLong("sent"))
                    + ":" + (e == null ? 0 : e.optLong("edited")) + ":" + (e == null ? 0 : e.optLong("unsent"))
                    + ":" + (e == null ? 0 : e.optLong("reacted"));
        } catch (Exception e) {
            return "";
        }
    }
}
