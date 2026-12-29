package org.messengpui.nativeapp;

import java.util.ArrayDeque;
import java.util.HashMap;
import java.util.Map;
import java.util.function.Consumer;

/**
 * Sends one text or some files to the chats a person picks, with no Android types so a host test can drive it.
 *
 * <p>One press queues one batch, and chats are served in the order they were pressed. A request
 * that may have left is never repeated. Several files go one after another, each as its own message, and a chat
 * gets the next one only after the last was confirmed. Pressing again after a proven miss goes on from that file.
 * A file a chat cannot take, such as one too large for its route, is left out there and the others still go.
 */
final class ForwardFlow {
    enum State { READY, WAITING, SENDING, SENT, FAILED, REFUSED, UNKNOWN }

    /**
     * Makes one file for one kind of chat, or hands back null. The answer comes on the main thread. The last file
     * handed out is no longer needed when the next is asked for.
     */
    interface Files {
        void prepare(int index, NativeSendFlow.Kind kind, Consumer<NativeSendFlow.File> done);
        /** Why a chat of this kind can never take this file, or null. */
        default String cannot(int index, NativeSendFlow.Kind kind) { return null; }
    }

    /** The message something is forwarded from. What another app shared has none. */
    static final class Original {
        /** Its ID when all of it is forwarded; null for one of several attachments. */
        final String message;

        Original(String message) { this.message = message; }

        /** What the list of chats is called. */
        static String title(Original from) { return from == null ? "Send to" : "Forward"; }
    }

    private static final class Row {
        State state = State.READY;
        /** Whether the message was asked for by its ID, and whether that failed so a copy goes instead. */
        boolean named, copy;
        String line = "";
        /** How many files this chat has, and which one is next. */
        int sent, next;
        /** Why a file was left out of this chat, or null. */
        String left;
        /** Whether the line says how far an upload is. */
        boolean progressing;
        long connection, revision;
        String caption = "";
    }

    private final NativeSendFlow.Sender sender;
    private final String text;
    private final Files files;
    private final Original from;
    private final int count;
    private final Runnable changed;
    private final Map<String, Row> rows = new HashMap<>();
    private final ArrayDeque<String> waiting = new ArrayDeque<>();
    private String active;
    private long request;
    private boolean closed;
    /**
     * Finds the card of a link in {@code text}, or is null when there is no link. Its answer, null for no card, comes on
     * the main thread. Asked only once a message to an encrypted chat is on its way: before that the person has not
     * agreed to visit the link, and other chats have their cards made by the server.
     */
    Consumer<Consumer<LinkDraft.Card>> cards;

    ForwardFlow(NativeSendFlow.Sender sender, String text, Files files, int count, Runnable changed) {
        this(sender, null, text, files, count, changed);
    }

    /** Exactly one of {@code text} and {@code files} is given. {@code from} is null for what another app shared. */
    ForwardFlow(NativeSendFlow.Sender sender, Original from, String text, Files files, int count, Runnable changed) {
        if ((text == null) == (files == null) || count < 1 || text != null && count > 1) throw new IllegalArgumentException("text or a file");
        this.sender = sender;
        this.from = from;
        this.text = text;
        this.files = files;
        this.count = count;
        this.changed = changed;
    }

    /**
     * The type to send a sound under. Encrypted chats take only two sound formats, both as voice messages, so
     * anything else is converted by {@link SoundNote}, or goes there as a plain file.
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

    /** Whether the line of a chat says how far an upload to it is. */
    boolean progressing(String thread) {
        Row row = rows.get(thread);
        return row != null && row.progressing;
    }

    /** Whether something is still on its way to a chat. */
    boolean busy() { return active != null; }

    boolean press(String thread) { return press(thread, ""); }

    boolean press(String thread, String caption) {
        State now = state(thread);
        if (closed || thread == null || now != State.READY && now != State.FAILED) return false;
        if (caption == null || !caption.isEmpty() && (files == null || count != 1)) return false;
        Row row = rows.computeIfAbsent(thread, unused -> new Row());
        row.caption = caption;
        row.connection = sender.connection();
        row.revision = sender.routeRevision(thread);
        waiting.add(thread);
        set(thread, State.WAITING, "Waiting…");
        next();
        return true;
    }

    private void next() {
        if (closed || active != null || waiting.isEmpty()) return;
        active = waiting.remove();
        step();
    }

    /** Sends the active chat the first thing it does not have yet. */
    private void step() {
        String thread = active;
        int index = rows.get(thread).next;
        set(thread, State.WAITING, count == 1 ? "Preparing…" : "Sending " + (index + 1) + " of " + count + "…");
        if (!current(thread)) return;
        boolean[] answered = {false};
        sender.checkThread(thread, kind -> {
            if (closed || answered[0]) return;
            answered[0] = true;
            if (!current(thread)) return;
            if (!kind.sends()) {
                finish(State.REFUSED, kind.held == null ? "You can\u2019t send to this chat" : kind.held);
            } else if (!sender.online(kind)) {
                finish(State.FAILED, "Not connected." + nothing());
            } else if (from != null && from.message != null && kind == NativeSendFlow.Kind.PLAIN && !rows.get(thread).copy) {
                // The server copies it, whatever its size, and says that it was forwarded.
                rows.get(thread).named = true;
                submitted(sender.forward(thread, from.message));
            } else if (text != null) {
                if (from != null) submitted(sender.sendForwarded(thread, kind, text));
                else if (cards == null || kind != NativeSendFlow.Kind.ENCRYPTED) submitted(sender.send(thread, kind, text));
                else {
                    boolean[] found = {false};
                    cards.accept(card -> {
                        if (closed || found[0]) return;
                        found[0] = true;
                        if (!current(thread)) return;
                        if (!sender.online(kind)) finish(State.FAILED, "Not connected." + nothing());
                        else submitted(card == null ? sender.send(thread, kind, text)
                                : sender.linked(thread, kind, null, text, card));
                    });
                }
            } else {
                String cannot = files.cannot(index, kind);
                if (cannot != null) {
                    rows.get(thread).left = cannot;
                    advance(thread);
                    return;
                }
                boolean[] made = {false};
                files.prepare(index, kind, file -> {
                    if (closed || made[0]) return;
                    made[0] = true;
                    if (!current(thread)) return;
                    if (!sender.online(kind)) finish(State.FAILED, "Not connected." + nothing());
                    else {
                        NativeSendFlow.File prepared = file == null ? null : file.withCaption(rows.get(thread).caption);
                        if (prepared == null) finish(State.FAILED, "Couldn\u2019t open the file." + nothing());
                        else submitted(from == null ? sender.sendFile(thread, kind, prepared)
                                : sender.sendFileForwarded(thread, kind, prepared));
                    }
                });
            }
        });
    }

    /** Recheck after every asynchronous step, including between two files in one batch. */
    private boolean current(String thread) {
        Row row = rows.get(thread);
        if (row.connection == 0 || sender.connection() != row.connection || !sender.allowed()) {
            finish(State.FAILED, "Connection changed." + nothing());
            return false;
        }
        if (row.revision < 0 || sender.routeRevision(thread) != row.revision) {
            finish(State.REFUSED, "This chat changed. Open the list again." + nothing());
            return false;
        }
        return true;
    }

    private String nothing() { return rows.get(active).sent == 0 ? " Nothing was sent." : ""; }

    private void submitted(long id) {
        if (id == 0) {
            finish(State.FAILED, "Not sent. The connection is not ready, or the message was refused.");
            return;
        }
        request = id;
        set(active, State.SENDING, sendingLine(rows.get(active)));
    }

    private String sendingLine(Row row) {
        return count == 1 ? NativeE2eeText.sendState("queued", null, 0)
                : "Sending " + (row.next + 1) + " of " + count + "\u2026";
    }

    /** Goes to the next file of the active chat, or ends it when there is none. */
    private void advance(String thread) {
        Row row = rows.get(thread);
        if (++row.next < count) {
            step();
            return;
        }
        if (row.left == null) finish(State.SENT, NativeE2eeText.sendState("confirmed", null, 0));
        // Something was left out for good, so there is nothing to press again.
        else finish(State.REFUSED, row.left);
    }

    /** Looks for news about the request in flight. */
    void refresh() {
        if (closed || request == 0) return;
        NativeSendFlow.Outcome outcome = sender.outcome(request);
        boolean known = outcome != null && NativeE2eeText.sendIsFinal(outcome.state);
        if (!known) {
            if (!sender.live()) finish(State.UNKNOWN, NativeE2eeText.sendState("unconfirmed", null, 0));
            else uploading();
            return;
        }
        if ("confirmed".equals(outcome.state)) {
            request = 0;
            rows.get(active).sent++;
            rows.get(active).progressing = false;
            advance(active);
            return;
        }
        Row row = rows.get(active);
        if (row.named && !row.copy && (NativeE2eeText.sendNotSent(outcome.state) || "rejected".equals(outcome.state))) {
            // Nothing arrived, so a copy cannot be a second one. An unclear answer never gets here.
            request = 0;
            row.copy = true;
            step();
            return;
        }
        String line = NativeE2eeText.sendState(outcome.state, outcome.reason, outcome.code);
        finish(NativeE2eeText.sendNotSent(outcome.state) ? State.FAILED
                : "rejected".equals(outcome.state) ? State.REFUSED : State.UNKNOWN, line);
    }

    /** Says how far a large upload is, when the session knows. */
    private void uploading() {
        String far = MediaProgress.line(sender.progress(request));
        if (far == null) return;
        Row row = rows.get(active);
        String line = (count == 1 ? "Sending\u2026 " : sendingLine(row) + " ") + far;
        if (line.equals(row.line)) return;
        row.progressing = true;
        set(active, State.SENDING, line);
    }

    private void finish(State state, String line) {
        String thread = active;
        int sent = rows.get(thread).sent;
        rows.get(thread).caption = "";
        rows.get(thread).progressing = false;
        active = null;
        request = 0;
        set(thread, state, state == State.SENT || sent == 0 ? line : sent + " of " + count + " sent. " + line);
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
     * @return how many pressed chats miss something because of this
     */
    int close() {
        if (closed) return 0;
        closed = true;
        int dropped = waiting.size() + (active != null && (request == 0 || rows.get(active).next + 1 < count) ? 1 : 0);
        waiting.clear();
        return dropped;
    }
}
