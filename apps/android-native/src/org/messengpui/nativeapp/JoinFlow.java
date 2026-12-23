package org.messengpui.nativeapp;

/**
 * The question before joining a group by its link, and the one request its button sends. Nothing is sent by
 * asking. No Android types, so a host test can drive it. All calls happen on one thread.
 *
 * <p>The server request behind it is unverified against a live account.
 */
final class JoinFlow {
    static final long POLL_MS = 300, TIMEOUT_MS = 60_000;

    static final String BUTTON = "Join group chat";
    /** The title and the second sentence are Messenger's words. */
    static final String QUESTION = "Join group chat?";
    static final String ABOUT = "If you join, you and other members will be able to make group calls and may see "
            + "info like Active Status and when messages have been seen.\n\nThe group’s members will see that you "
            + "joined. Its name can’t be shown before you join.";
    static final String JOINING = "Joining chat…";
    static final String FAILED = "Couldn’t join group";
    static final String NOT_CONFIRMED = "Not confirmed. You may or may not have joined. It will not be sent "
            + "again; check your chats before opening the link again.";

    interface Port {
        /** The running session of this account, or 0. */
        long handle();
        boolean online();
        boolean sendingAllowed();
        long join(long handle, String hash);
        String state(long handle, long request);
    }

    interface Screen {
        void show(String text, boolean canJoin, boolean browser);
        /** The group was joined and its chat is saved. */
        void open(String thread);
    }

    private final String hash;
    private final Port port;
    private final NewMessageFlow.Timer timer;
    private final Screen screen;
    private long session, request;
    private boolean sent, closed;
    private Runnable poll;

    JoinFlow(String hash, Port port, NewMessageFlow.Timer timer, Screen screen) {
        this.hash = hash;
        this.port = port;
        this.timer = timer;
        this.screen = screen;
    }

    /** Whether the request left, and for a screen made again, what it was. */
    boolean sent() { return sent; }
    long session() { return session; }
    long request() { return request; }

    void ask() { question(null); }

    private void question(String note) {
        screen.show(QUESTION + "\n\n" + ABOUT + (note == null ? "" : "\n\n" + note), true, false);
    }

    /** The button. The press is the consent. A refusal sends nothing and leaves the button. */
    void tap() {
        if (closed || sent) return;
        if (!port.sendingAllowed()) {
            question(ChatManageFlow.SENDING_OFF);
            return;
        }
        long now = port.handle();
        if (now == 0 || !port.online()) {
            question(ChatManageFlow.OFFLINE);
            return;
        }
        long number = port.join(now, hash);
        if (number == 0) {
            question(PollFlow.REFUSED);
            return;
        }
        follow(now, number);
    }

    /** For a screen made again after the request left: it is followed, never sent again. */
    void restore(long session, long request) {
        if (!closed && !sent) follow(session, request);
    }

    private void follow(long of, long number) {
        sent = true;
        session = of;
        request = number;
        screen.show(JOINING, false, false);
        long deadline = timer.now() + TIMEOUT_MS;
        poll = () -> {
            if (closed) return;
            // Request numbers restart with each session.
            String state = session != 0 && port.handle() == session ? port.state(session, request) : "absent";
            if (("queued".equals(state) || "sent".equals(state)) && timer.now() < deadline) {
                timer.post(poll, POLL_MS);
            } else if (state != null && state.startsWith("done:")) {
                screen.open(state.substring(5));
            } else {
                screen.show("failed".equals(state) ? FAILED : NOT_CONFIRMED, false, true);
            }
        };
        timer.post(poll, POLL_MS);
    }

    void close() {
        closed = true;
        if (poll != null) timer.cancel(poll);
        poll = null;
    }
}
