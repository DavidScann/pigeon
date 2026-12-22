package org.messengpui.nativeapp;

import java.util.ArrayDeque;
import java.util.HashMap;
import java.util.Map;
import java.util.function.Consumer;

/**
 * Sends one text or one file to the chats a person picks, with no Android types so a host test can drive it.
 *
 * <p>One press is one request, and chats are served one after another in the order they were pressed. A request
 * that may have left is never repeated. Only a chat where nothing was sent can be pressed again.
 */
final class ForwardFlow {
    enum State { READY, WAITING, SENDING, SENT, FAILED, REFUSED, UNKNOWN }

    /** Makes the file for one kind of chat, or hands back null. The answer comes on the main thread. */
    interface Files {
        void prepare(NativeSendFlow.Kind kind, Consumer<NativeSendFlow.File> done);
    }

    private static final class Row {
        State state = State.READY;
        String line = "";
    }

    private final NativeSendFlow.Sender sender;
    private final String text;
    private final Files files;
    private final Runnable changed;
    private final Map<String, Row> rows = new HashMap<>();
    private final ArrayDeque<String> waiting = new ArrayDeque<>();
    private String active;
    private long request;
    private boolean closed;

    /** Exactly one of {@code text} and {@code files} is given. */
    ForwardFlow(NativeSendFlow.Sender sender, String text, Files files, Runnable changed) {
        if ((text == null) == (files == null)) throw new IllegalArgumentException("text or a file");
        this.sender = sender;
        this.text = text;
        this.files = files;
        this.changed = changed;
    }

    /**
     * The type to send a sound under. Encrypted chats take only two sound formats, both as voice messages, so
     * anything else goes there as a plain file.
     */
    static String audioMime(String mime, byte[] data, boolean encrypted) {
        if ("audio/ogg".equals(mime)) {
            // The first page of an Opus stream carries this name after its 28-byte header.
            byte[] head = "OpusHead".getBytes(java.nio.charset.StandardCharsets.US_ASCII);
            boolean opus = data.length >= 28 + head.length;
            for (int i = 0; opus && i < head.length; i++) opus = data[28 + i] == head[i];
            if (opus) return "audio/ogg; codecs=opus";
        }
        return !encrypted || "audio/mp4".equals(mime) ? mime : "application/octet-stream";
    }

    State state(String thread) {
        Row row = rows.get(thread);
        return row == null ? State.READY : row.state;
    }

    /** What to say about a chat, empty until it is pressed. */
    String line(String thread) {
        Row row = rows.get(thread);
        return row == null ? "" : row.line;
    }

    /** Whether something is still on its way to a chat. */
    boolean busy() { return active != null; }

    boolean press(String thread) {
        State now = state(thread);
        if (closed || thread == null || now != State.READY && now != State.FAILED) return false;
        waiting.add(thread);
        set(thread, State.WAITING, "Waiting…");
        next();
        return true;
    }

    private void next() {
        if (closed || active != null || waiting.isEmpty()) return;
        String thread = active = waiting.remove();
        set(thread, State.WAITING, "Preparing…");
        boolean[] answered = {false};
        sender.checkThread(thread, kind -> {
            if (closed || answered[0]) return;
            answered[0] = true;
            if (!kind.sends()) {
                finish(State.REFUSED, kind.held == null ? "You can\u2019t send to this chat" : kind.held);
            } else if (!sender.online(kind)) {
                finish(State.FAILED, "Not connected. Nothing was sent.");
            } else if (text != null) {
                submitted(sender.send(thread, kind, text));
            } else {
                boolean[] made = {false};
                files.prepare(kind, file -> {
                    if (closed || made[0]) return;
                    made[0] = true;
                    if (file == null) finish(State.FAILED, "Couldn\u2019t open the file. Nothing was sent.");
                    else submitted(sender.sendFile(thread, kind, file));
                });
            }
        });
    }

    private void submitted(long id) {
        if (id == 0) {
            finish(State.FAILED, "Not sent. The connection is not ready, or the message was refused.");
            return;
        }
        request = id;
        set(active, State.SENDING, NativeE2eeText.sendState("queued", null, 0));
    }

    /** Looks for news about the request in flight. */
    void refresh() {
        if (closed || request == 0) return;
        NativeSendFlow.Outcome outcome = sender.outcome(request);
        boolean known = outcome != null && NativeE2eeText.sendIsFinal(outcome.state);
        if (!known) {
            if (!sender.live()) finish(State.UNKNOWN, NativeE2eeText.sendState("unconfirmed", null, 0));
            return;
        }
        String line = NativeE2eeText.sendState(outcome.state, outcome.reason, outcome.code);
        finish("confirmed".equals(outcome.state) ? State.SENT
                : NativeE2eeText.sendNotSent(outcome.state) ? State.FAILED
                : "rejected".equals(outcome.state) ? State.REFUSED : State.UNKNOWN, line);
    }

    private void finish(State state, String line) {
        String thread = active;
        active = null;
        request = 0;
        set(thread, state, line);
        next();
    }

    private void set(String thread, State state, String line) {
        Row row = rows.get(thread);
        if (row == null) rows.put(thread, row = new Row());
        row.state = state;
        row.line = line;
        changed.run();
    }

    /**
     * Chats that still wait are dropped. A request already handed over continues on its own.
     *
     * @return how many pressed chats get nothing because of this
     */
    int close() {
        if (closed) return 0;
        closed = true;
        int dropped = waiting.size() + (active != null && request == 0 ? 1 : 0);
        waiting.clear();
        return dropped;
    }
}
