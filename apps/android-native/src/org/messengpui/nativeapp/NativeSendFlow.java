package org.messengpui.nativeapp;

import java.util.List;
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
        final String name, mime, caption;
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
            this(name, mime, bytes, sticker, gif, voiceNote, width, height, thumbnail, "");
        }
        private File(String name, String mime, byte[] bytes, boolean sticker, boolean gif, boolean voiceNote,
                int width, int height, byte[] thumbnail, String caption) {
            this.name = name; this.mime = mime; this.bytes = bytes; this.sticker = sticker;
            this.caption = caption;
            this.gif = gif; this.voiceNote = voiceNote;
            this.width = width; this.height = height; this.thumbnail = thumbnail;
        }

        static boolean supportsCaption(String mime) {
            return "image/jpeg".equals(mime) || "image/png".equals(mime) || "image/webp".equals(mime)
                    || "image/gif".equals(mime) || "video/mp4".equals(mime);
        }

        /** Reuse the prepared buffers. Each Send gets its own immutable caption. */
        File withCaption(String words) {
            if (words == null || words.isEmpty()) return this;
            if (sticker || voiceNote || !supportsCaption(mime)) return null;
            return new File(name, mime, bytes, sticker, gif, voiceNote, width, height, thumbnail, words);
        }
    }

    enum Kind {
        READ_ONLY, PLAIN, ENCRYPTED,
        /** Held by its folder: nothing is sent, and the composer says why. */
        REQUEST("Accept this request to reply"),
        SPAM("This chat is in Spam, so you can\u2019t reply here"),
        HIDDEN("This chat is hidden, so you can\u2019t reply here"),
        BLOCKED("You blocked this person. Unblock to reply.");

        final String held;
        Kind() { this(null); }
        Kind(String held) { this.held = held; }

        /** Whether this is a route something can be sent over. */
        boolean sends() { return this == PLAIN || this == ENCRYPTED; }
    }

    /** What the session behind the bar can do. Every call is made on the main thread. */
    interface Sender {
        /** Whether the person switched sending on for this account. */
        boolean allowed();

        /** Identifies the current connection while a draft erase is pending. */
        default long connection() { return allowed() ? 1 : 0; }
        default long routeRevision(String thread) { return 0; }
        default Tracking tracking() { return new Tracking(); }
        default boolean online(Kind kind) { return allowed(); }

        /** Asks whether the thread can be sent into: a plain thread, or an encrypted chat with one other person or a group we are in. {@code done} runs on the main thread. */
        void checkThread(String threadId, Consumer<Kind> done);

        /** Hands one text to the session once. 0 means it was refused and nothing was queued. */
        long send(String threadId, Kind kind, String text);

        default void typing(String thread, Kind kind, boolean active) {}

        default long reply(String thread, Kind kind, String target, String text) { return 0; }

        /** One text with mentions; {@code target} is the message replied to, or null. */
        default long mention(String thread, Kind kind, String target, String text, String[] ids, int[] spans) { return 0; }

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

    /** One account's outstanding request. Retained in memory only, with no Activity,
     * callbacks, media, or quoted content. There is deliberately no dispatch method.
     * A terminal result drops the text unless delivery was conclusively ruled out. */
    static final class Tracking {
        long sentOn;
        private long request, route;
        private String thread, line = "", pendingText, reply;
        private Kind kind;
        private boolean unknown, confirmed;
    }

    private final Sender sender;
    private final Runnable changed;
    private final Tracking tracked;
    private String threadId, restore, restoreReply;
    private Kind kind = Kind.READ_ONLY;
    private long generation;
    private long checkedConnection, checkedRoutes;
    private boolean checking;
    private boolean typing;
    private long lastInput, lastComposing;

    /** User changes only. A paused signal is sent on empty input, send, exit or inactivity. */
    void inputChanged(boolean hasText, long nowMs) {
        if (!hasText || !online()) { pauseTyping(); return; }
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
        if (typing && online()) sender.typing(threadId, kind, false);
        typing = false;
    }

    NativeSendFlow(Sender sender, Runnable changed) {
        this.sender = sender;
        tracked = sender == null ? new Tracking() : sender.tracking();
        this.changed = changed == null ? () -> { } : changed;
    }

    /** Whether the bar is shown: an allowed, checked, sendable conversation is open. */
    boolean visible() { return threadId != null && kind.sends(); }

    /** Why the open conversation cannot be written in, when its folder is the reason. Null otherwise. */
    String held() { return threadId == null ? null : kind.held; }

    Kind kind() { return kind; }

    /** Whether {@link #kind()} is being read again and may be about to change. */
    boolean checking() { return checking; }

    /** Identifies the open conversation, even across a close and reopen with the same ID. */
    long generation() { return generation; }

    /** Whether Send can be pressed. It cannot while any request waits for its result. */
    boolean online() {
        return visible() && !checking && sender != null && sender.allowed() && checkedConnection != 0
                && checkedConnection == sender.connection() && checkedRoutes >= 0
                && checkedRoutes == sender.routeRevision(threadId) && sender.online(kind);
    }

    boolean canSend() { return !sending() && online(); }

    long connection() { return canSend() && sender != null ? sender.connection() : 0; }

    /** Polling only triggers a new database read for a new session or changed directory. */
    boolean needsCheck(String thread) {
        return sender != null && sender.allowed() && sender.connection() != 0
                && (checkedConnection != sender.connection() || checkedRoutes < 0 || checkedRoutes != sender.routeRevision(thread));
    }

    /** Whether a request is waiting for the session to say how it ended. */
    boolean sending() { return tracked.request != 0; }

    /**
     * The text of the new message now being sent into the open conversation, or null. Only a text or a
     * reply has one; a request that ended, however it ended, has none.
     */
    String sendingText() {
        return sending() && threadId != null && threadId.equals(tracked.thread) ? tracked.pendingText : null;
    }

    /** The line under the text box for the open conversation: empty, or the state of its newest send. */
    String line() { return threadId != null && threadId.equals(tracked.thread) ? tracked.line : ""; }

    /** True while the last outcome shown is "not confirmed", which is never resolved by sending again. */
    boolean unknown() { return tracked.unknown && threadId != null && threadId.equals(tracked.thread); }

    /** True when the last request ended with the server accepting it. */
    boolean confirmed() { return tracked.confirmed && threadId != null && threadId.equals(tracked.thread); }

    /** Text to put back in the box after a request that provably never left, once. Null otherwise. */
    String takeRestore() {
        String text = restore;
        restore = null;
        return text;
    }

    String takeRestoredReply() {
        String id = restoreReply;
        restoreReply = null;
        return id;
    }

    /** A conversation was opened. The bar appears only for an allowed conversation the session can send into. */
    void open(String thread) {
        pauseTyping();
        generation++;
        threadId = thread == null || thread.isEmpty() ? null : thread;
        kind = Kind.READ_ONLY;
        restore = restoreReply = null;
        checking = false;
        checkedConnection = 0;
        if (threadId == null || sender == null || !sender.allowed()) { threadId = null; fire(); return; }
        checkRoute(threadId);
    }

    void recheck(String thread) {
        pauseTyping();
        generation++;
        threadId = thread;
        restore = restoreReply = null;
        checkRoute(thread);
    }

    private void checkRoute(String opened) {
        final long mine = generation;
        checkedConnection = sender.connection();
        checkedRoutes = sender.routeRevision(opened);
        checking = true;
        sender.checkThread(opened, answer -> {
            if (mine != generation || !opened.equals(threadId)) return;
            checking = false;
            if (needsCheck(opened) || !sender.allowed()) { checkedConnection = 0; fire(); return; }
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
        checking = false;
        threadId = null;
        kind = Kind.READ_ONLY;
        restore = restoreReply = null;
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

    /**
     * {@link #submit} for text naming people. Names that are no longer exactly in the text refuse the
     * send; without any this is exactly the plain send.
     */
    boolean submit(String text, List<Mentions.Span> mentions) {
        if (mentions.isEmpty()) return submit(text);
        if (!canSend() || !sender.allowed() || !fits(text, mentions)) return false;
        return accepted(sender.mention(threadId, kind, null, text, Mentions.ids(mentions), Mentions.pairs(mentions)), text);
    }

    boolean submitReply(String target, String messageId, String text, List<Mentions.Span> mentions) {
        if (mentions.isEmpty()) return submitReply(target, messageId, text);
        if (!canReact(target) || messageId == null || messageId.isEmpty() || !fits(text, mentions)) return false;
        return accepted(sender.mention(target, kind, messageId, text, Mentions.ids(mentions), Mentions.pairs(mentions)),
                text, messageId);
    }

    private static boolean fits(String text, List<Mentions.Span> mentions) {
        return text != null && !text.trim().isEmpty() && Mentions.valid(text, mentions).size() == mentions.size();
    }

    boolean submitReply(String target, String messageId, String text) {
        if (!canReact(target) || messageId == null || messageId.isEmpty() || text == null || text.trim().isEmpty()) return false;
        return accepted(sender.reply(target, kind, messageId, text), text, messageId);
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
        return !sending() && reaches(target);
    }

    /** Whether {@code target} is the open chat and can be sent into, now or once a send in flight is answered. */
    boolean reaches(String target) {
        return online() && threadId.equals(target) && sender != null && sender.allowed();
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
        return accepted(id, text, null);
    }

    private boolean accepted(long id, String text, String reply) {
        tracked.thread = threadId;
        tracked.unknown = tracked.confirmed = false;
        if (id == 0) {
            restore = text;
            restoreReply = reply;
            tracked.line = "Not sent. The connection is not ready, or the message was refused.";
            fire();
            return false;
        }
        pauseTyping();
        tracked.request = id;
        tracked.kind = kind;
        tracked.route = checkedRoutes;
        tracked.pendingText = text;
        tracked.reply = reply;
        restore = restoreReply = null;
        tracked.line = NativeE2eeText.sendState("queued", null, 0);
        fire();
        return true;
    }

    /** Looks for news about the request in flight. Call it whenever the session's status may have changed. */
    void refresh() {
        if (!sending() || sender == null) return;
        Outcome outcome = sender.outcome(tracked.request);
        if (outcome == null || !sender.live() && !NativeE2eeText.sendIsFinal(outcome.state)) {
            if (!sender.live()) finish("unconfirmed", "session_ended", 0);
            return;
        }
        if (NativeE2eeText.sendIsFinal(outcome.state)) {
            if (NativeE2eeText.sendNotSent(outcome.state) && threadId != null && threadId.equals(tracked.thread)) {
                // Recreation may race the terminal result. Wait for the new route
                // check before returning any definitely unsent text.
                if (checking && sender.live()) return;
                if (kind == tracked.kind && tracked.route == sender.routeRevision(threadId)) {
                    restore = tracked.pendingText;
                    restoreReply = tracked.reply;
                }
            }
            finish(outcome.state, outcome.reason, outcome.code);
        } else {
            String next = NativeE2eeText.sendState(outcome.state, outcome.reason, outcome.code);
            if (!next.equals(tracked.line)) { tracked.line = next; fire(); }
        }
    }

    private void finish(String state, String reason, long code) {
        tracked.line = NativeE2eeText.sendState(state, reason, code);
        tracked.unknown = "unconfirmed".equals(state);
        tracked.confirmed = "confirmed".equals(state);
        tracked.request = 0;
        tracked.pendingText = tracked.reply = null;
        fire();
    }

    private void fire() { changed.run(); }
}
