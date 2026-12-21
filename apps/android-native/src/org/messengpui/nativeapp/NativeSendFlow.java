package org.messengpui.nativeapp;

import java.util.function.Consumer;

/**
 * What the compose bar of a chat is doing, with no Android types so a host test can drive it.
 *
 * <p>The rule that matters: one press of Send is one request, and a request is never repeated by this
 * class. After the press the bar is locked until the connection reports how it ended. Nothing here
 * resends, and a message whose delivery is not known is never offered again; the person is told to look
 * at their phone. Only a request that provably never left (the session refused it, or it was not sent)
 * returns its text to the box so it can be sent again by hand.
 */
final class NativeSendFlow {
    static final class File {
        final String name, mime;
        final byte[] bytes, thumbnail;
        final boolean sticker;
        /** A converted GIF: {@code mime} must be video/mp4, and the receiver plays it as a looping GIF. */
        final boolean gif;
        /** An audio upload marked as push-to-talk in its encrypted message. */
        final boolean voiceNote;
        final int width, height;
        File(String name, String mime, byte[] bytes, boolean sticker, int width, int height, byte[] thumbnail) {
            this(name, mime, bytes, sticker, false, false, width, height, thumbnail);
        }
        File(String name, String mime, byte[] bytes, boolean sticker, boolean gif, int width, int height, byte[] thumbnail) {
            this(name, mime, bytes, sticker, gif, false, width, height, thumbnail);
        }
        File(String name, String mime, byte[] bytes, boolean sticker, boolean gif, boolean voiceNote,
                int width, int height, byte[] thumbnail) {
            this.name = name; this.mime = mime; this.bytes = bytes; this.sticker = sticker;
            this.gif = gif; this.voiceNote = voiceNote;
            this.width = width; this.height = height; this.thumbnail = thumbnail;
        }
    }

    enum Kind { READ_ONLY, PLAIN, ENCRYPTED }

    /** What the session behind the bar can do. Every call is made on the main thread. */
    interface Sender {
        /** Whether the person switched sending on for this account. */
        boolean allowed();

        /** Identifies the current connection while a draft erase is pending. */
        default long connection() { return allowed() ? 1 : 0; }

        /** Asks whether the thread can be sent into: a plain thread, or an encrypted chat with exactly one other person. {@code done} runs on the main thread. */
        void checkThread(String threadId, Consumer<Kind> done);

        /** Hands one text to the session once. 0 means it was refused and nothing was queued. */
        long send(String threadId, Kind kind, String text);

        default void typing(String thread, Kind kind, boolean active) {}

        default long reply(String thread, Kind kind, String target, String text) { return 0; }

        default long sticker(String thread, String source, String id, long expected) { return 0; }

        default long sendFile(String thread, Kind kind, File file) { return 0; }

        /** Hands one reaction (an empty emoji removes it) to the session once. 0 means refused and nothing was queued. */
        default long react(String thread, Kind kind, String messageId, String emoji) { return 0; }

        /** Edits one of the account's own messages once, replacing its text. 0 means refused and nothing was queued. */
        default long edit(String thread, Kind kind, String messageId, String newText) { return 0; }

        /** Unsends (deletes for everyone) one of the account's own messages once. 0 means refused and nothing was queued. */
        default long unsend(String thread, Kind kind, String messageId) { return 0; }

        /** The newest known state of one request, or null while the session has not reported it yet. */
        Outcome outcome(long request);

        /** Whether the session can still report. False after it stopped or was signed out. */
        boolean live();
    }

    /** One request's state as the session reports it: no message text, only a state and reasons. */
    static final class Outcome {
        final String state, reason;
        final long code;

        Outcome(String state, String reason, long code) {
            this.state = state == null ? "" : state;
            this.reason = reason;
            this.code = code;
        }
    }

    private final Sender sender;
    private final Runnable changed;
    private String threadId, line = "", lineThread, restore, requestThread, pendingText;
    private Kind kind = Kind.READ_ONLY, requestKind;
    private boolean unknown;
    private long request, generation;
    private boolean typing;
    private long lastInput, lastComposing;

    /** User changes only. A paused signal is sent on empty input, send, exit or inactivity. */
    void inputChanged(boolean hasText, long nowMs) {
        if (!hasText || !visible() || sender == null || !sender.allowed()) { pauseTyping(); return; }
        lastInput = nowMs;
        if (!typing || nowMs - lastComposing >= 5000) {
            typing = true;
            lastComposing = nowMs;
            sender.typing(threadId, kind, true);
        }
    }

    void expireTyping(long nowMs) {
        if (typing && nowMs - lastInput >= 4000) pauseTyping();
    }

    void pauseTyping() {
        if (typing && visible() && sender != null && sender.allowed()) sender.typing(threadId, kind, false);
        typing = false;
    }

    NativeSendFlow(Sender sender, Runnable changed) {
        this.sender = sender;
        this.changed = changed == null ? () -> { } : changed;
    }

    /** Whether the bar is shown: an allowed, checked, sendable conversation is open. */
    boolean visible() { return threadId != null && kind != Kind.READ_ONLY; }

    Kind kind() { return kind; }

    /** Identifies the open conversation, even across a close and reopen with the same ID. */
    long generation() { return generation; }

    /** Whether Send can be pressed. It cannot while any request waits for its result. */
    boolean canSend() { return visible() && request == 0; }

    long connection() { return canSend() && sender != null ? sender.connection() : 0; }

    /** Whether a request is waiting for the session to say how it ended. */
    boolean sending() { return request != 0; }

    /** The line under the text box for the open conversation: empty, or the state of its newest send. */
    String line() { return threadId != null && threadId.equals(lineThread) ? line : ""; }

    /** True while the last outcome shown is "not confirmed", which is never resolved by sending again. */
    boolean unknown() { return unknown && threadId != null && threadId.equals(lineThread); }

    /** Text to put back in the box after a request that provably never left, once. Null otherwise. */
    String takeRestore() {
        String text = restore;
        restore = null;
        return text;
    }

    /** A conversation was opened. The bar appears only for an allowed conversation the session can send into. */
    void open(String thread) {
        pauseTyping();
        generation++;
        threadId = thread == null || thread.isEmpty() ? null : thread;
        kind = Kind.READ_ONLY;
        restore = null;
        if (threadId == null || sender == null || !sender.allowed()) { threadId = null; fire(); return; }
        final long mine = generation;
        final String opened = threadId;
        sender.checkThread(opened, answer -> {
            if (mine != generation || !opened.equals(threadId)) return;
            kind = answer != null && sender.allowed() ? answer : Kind.READ_ONLY;
            if (kind == Kind.READ_ONLY) threadId = null;
            fire();
        });
        fire();
    }

    /** The conversation was closed. A request still in flight stays tracked. */
    void close() {
        pauseTyping();
        generation++;
        threadId = null;
        kind = Kind.READ_ONLY;
        restore = null;
        fire();
    }

    /**
     * One press of Send. True when one request was handed to the session. A blank text or a bar that
     * cannot send hands nothing over; a refusal hands nothing over either, puts the text back and says so.
     */
    boolean submit(String text) {
        if (!canSend() || sender == null || !sender.allowed()) return false;
        if (text == null || text.trim().isEmpty()) return false;
        return accepted(sender.send(threadId, kind, text), text);
    }

    boolean submitReply(String target, String messageId, String text) {
        if (!canReact(target) || messageId == null || messageId.isEmpty() || text == null || text.trim().isEmpty()) return false;
        return accepted(sender.reply(target, kind, messageId, text), text);
    }

    boolean submitSticker(String target, String source, String id, long expected) {
        if (!canReact(target) || kind != Kind.PLAIN || expected <= 0 || source == null || source.isEmpty()
                || id == null || id.isEmpty()) return false;
        return accepted(sender.sticker(target, source, id, expected), null);
    }

    boolean submitFile(String target, File file) {
        if (!canSend() || !threadId.equals(target) || !sender.allowed()
                || file == null || file.bytes == null || file.bytes.length == 0 || file.bytes.length > 8 * 1024 * 1024
                || file.sticker && !"image/webp".equals(file.mime)
                || file.gif && (kind != Kind.ENCRYPTED || file.sticker || !"video/mp4".equals(file.mime))
                || file.voiceNote && (file.sticker || file.gif || !("audio/ogg; codecs=opus".equals(file.mime) || "audio/mp4".equals(file.mime)))
                || kind == Kind.ENCRYPTED && "image/gif".equals(file.mime)) return false;
        return accepted(sender.sendFile(target, kind, file), null);
    }

    /** Whether a reaction can be sent into the open conversation now: a checked chat with nothing in flight. */
    boolean canReact(String target) {
        return canSend() && threadId.equals(target) && sender != null && sender.allowed();
    }

    /**
     * One reaction, one request, on the same terms as a text: nothing in flight, the switch on, the session
     * takes it or refuses it, and it is never repeated. An empty
     * {@code emoji} removes the person's reaction.
     */
    boolean submitReaction(String target, String messageId, String emoji) {
        if (!canReact(target) || messageId == null || messageId.isEmpty() || emoji == null) return false;
        return accepted(sender.react(target, kind, messageId, emoji), null);
    }

    /** Whether an edit or an unsend can be requested for this conversation. */
    boolean canModify(String target) {
        return canReact(target);
    }

    /**
     * One edit, one request, on the same terms as a reaction: nothing in flight, the switch on, the
     * session takes it or refuses it, and it is never repeated. The new text must be usable; its length
     * bound is the send bound, checked by the session. Whether the target is really the person's own
     * message in this thread is checked by the session before anything goes out.
     */
    boolean submitEdit(String target, String messageId, String newText) {
        if (!canModify(target) || messageId == null || messageId.isEmpty() || newText == null || newText.trim().isEmpty()) return false;
        return accepted(sender.edit(target, kind, messageId, newText), null);
    }

    /** One unsend, one request, on the same terms as {@link #submitEdit}. Never repeated. */
    boolean submitUnsend(String target, String messageId) {
        if (!canModify(target) || messageId == null || messageId.isEmpty()) return false;
        return accepted(sender.unsend(target, kind, messageId), null);
    }

    private boolean accepted(long id, String text) {
        lineThread = threadId;
        unknown = false;
        if (id == 0) {
            restore = text;
            line = "Not sent. The connection is not ready, or the message was refused.";
            fire();
            return false;
        }
        pauseTyping();
        request = id;
        requestThread = threadId;
        requestKind = kind;
        pendingText = text;
        restore = null;
        line = NativeE2eeText.sendState("queued", null, 0);
        fire();
        return true;
    }

    /** Looks for news about the request in flight. Call it whenever the session's status may have changed. */
    void refresh() {
        if (request == 0 || sender == null) return;
        Outcome outcome = sender.outcome(request);
        if (outcome == null || !sender.live() && !NativeE2eeText.sendIsFinal(outcome.state)) {
            // The session is gone without a word about this request: whether it arrived is not known.
            if (!sender.live()) finish("unconfirmed", "session_ended", 0);
            return;
        }
        if (NativeE2eeText.sendIsFinal(outcome.state)) {
            if (NativeE2eeText.sendNotSent(outcome.state) && kind == requestKind && threadId != null && threadId.equals(requestThread)) {
                // Nothing left this phone, so the text may be sent again by hand.
                restore = pendingText;
            }
            finish(outcome.state, outcome.reason, outcome.code);
        } else {
            String next = NativeE2eeText.sendState(outcome.state, outcome.reason, outcome.code);
            if (!next.equals(line)) { line = next; fire(); }
        }
    }

    private void finish(String state, String reason, long code) {
        line = NativeE2eeText.sendState(state, reason, code);
        lineThread = requestThread;
        unknown = "unconfirmed".equals(state);
        request = 0;
        requestThread = null;
        pendingText = null;
        fire();
    }

    private void fire() { changed.run(); }
}
