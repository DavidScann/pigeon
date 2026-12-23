package org.messengpui.nativeapp;

import java.util.HashMap;
import java.util.Map;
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
        final long appearance, directory;
        /** Moves when a request for older messages or chats ends. */
        final long history;
        private final boolean gatewayLive, encryptedOnline, savedInbox, permanent;
        private final String connection;
        /** True when this phone's key for encrypted chats could not be opened. */
        final boolean e2eeKeyUnavailable;

        Snapshot(Phase phase, long handle, String account, String status, boolean e2eeKeyUnavailable) {
            this(phase, handle, account, status, e2eeKeyUnavailable, false);
        }

        Snapshot(Phase phase, long handle, String account, String status, boolean e2eeKeyUnavailable,
                boolean savedInbox) {
            this.phase = phase;
            this.handle = handle;
            this.account = account;
            this.status = status;
            JSONObject parsed = parse(status);
            JSONObject sealed = parsed == null ? null : parsed.optJSONObject("e2ee");
            this.inboxSignature = signature(parsed);
            this.appearance = parsed == null ? 0 : parsed.optLong("appearance");
            this.directory = parsed == null ? 0 : parsed.optLong("directory");
            this.history = parsed == null ? 0 : parsed.optLong("history");
            this.connection = parsed == null ? "" : parsed.optString("phase");
            this.gatewayLive = "live".equals(connection);
            this.permanent = parsed != null && parsed.optBoolean("permanent");
            this.savedInbox = savedInbox;
            this.encryptedOnline = sealed != null && "online".equals(sealed.optString("phase"));
            this.e2eeKeyUnavailable = e2eeKeyUnavailable;
        }

        /** The gateway is connected and synced, whatever may be sent over it. */
        boolean live() { return gatewayLive; }

        /** A local session can open its own saved rows before the network answers.
         * The reader still checks the database owner, integrity and expiry on every read. */
        boolean canOpenInbox(String owner) {
            return phase == Phase.RUNNING && handle != 0 && account != null && account.equals(owner)
                    && !permanent && (gatewayLive || savedInbox);
        }

        boolean rejected() { return phase == Phase.RUNNING && permanent; }

        String connectionLine() {
            if (gatewayLive) return "";
            if (rejected()) return "Session expired";
            if (phase == Phase.IDLE || "disconnected".equals(connection)
                    || "failed".equals(connection) || "stopped".equals(connection)) return "Offline";
            return "Connecting…";
        }

        boolean canSend(NativeSendFlow.Kind kind) {
            return phase == Phase.RUNNING && handle != 0 && !permanent &&
                    (kind == NativeSendFlow.Kind.PLAIN && gatewayLive
                    || kind == NativeSendFlow.Kind.ENCRYPTED && encryptedOnline && !e2eeKeyUnavailable);
        }
    }

    static final Snapshot IDLE = new Snapshot(Phase.IDLE, 0, null, null, false);

    private static volatile Snapshot current = IDLE;
    /** Set by the screen while it signs out, so the service does not reconnect underneath it. */
    static volatile boolean signingOut;

    /** Stands for one chat screen, the app's or a bubble's, so that this holds no activity. */
    static final class Screen {
        final boolean bubble;
        Screen(boolean bubble) { this.bubble = bubble; }
    }

    /** The screens in use now, each with the chat it shows or null. */
    private static final Map<Screen, String> WATCHING = new HashMap<>();

    private MessengerSyncState() {}

    /** A resumed chat screen and what it shows. The service polls faster while there is one. */
    static synchronized void watch(Screen screen, String thread) { WATCHING.put(screen, thread); }

    static synchronized void leave(Screen screen) { WATCHING.remove(screen); }

    static synchronized boolean watched() { return !WATCHING.isEmpty(); }

    /** Whether this screen is resumed. */
    static synchronized boolean watching(Screen screen) { return screen != null && WATCHING.containsKey(screen); }

    /** Whether what this screen draws is being looked at: it is resumed and no open bubble lies over it. */
    static synchronized boolean seen(Screen screen) {
        if (!watching(screen)) return false;
        if (screen.bubble) return true;
        for (Screen other : WATCHING.keySet()) if (other.bubble) return false;
        return true;
    }

    /** Whether this chat is being looked at. Its messages do not notify. */
    static synchronized boolean open(String thread) {
        if (thread == null) return false;
        for (Map.Entry<Screen, String> one : WATCHING.entrySet())
            if (thread.equals(one.getValue()) && seen(one.getKey())) return true;
        return false;
    }

    static Snapshot get() { return current; }

    static void set(Snapshot next) { current = next; }

    /** The screen asked for the service: show "loading" until the service reports in. No-op when it already has. */
    static void requested() {
        if (current.phase != Phase.RUNNING && current.phase != Phase.STARTING) current = new Snapshot(Phase.STARTING, 0, null, null, false);
    }

    /** Changes whenever the saved counts move, so a listener knows to re-read the inbox. */
    static String signature(String snapshot) {
        return signature(parse(snapshot));
    }

    private static JSONObject parse(String snapshot) {
        if (snapshot == null) return null;
        try { return new JSONObject(snapshot); }
        catch (Exception unreadable) { return null; }
    }

    private static String signature(JSONObject s) {
        if (s == null) return "";
        JSONObject e = s.optJSONObject("e2ee");
        return s.optLong("threads") + ":" + s.optLong("encrypted_threads") + ":" + s.optLong("messages") + ":" + s.optLong("changes")
                + ":" + (e == null ? 0 : e.optLong("saved")) + ":" + (e == null ? 0 : e.optLong("sent"))
                + ":" + (e == null ? 0 : e.optLong("edited")) + ":" + (e == null ? 0 : e.optLong("unsent"))
                + ":" + (e == null ? 0 : e.optLong("reacted"));
    }
}
