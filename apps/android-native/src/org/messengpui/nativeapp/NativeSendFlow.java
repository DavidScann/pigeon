package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.Iterator;
import java.util.List;
import java.util.function.Consumer;
import java.util.function.LongSupplier;
import java.util.function.Predicate;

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
    /** How long a confirmed row waits for its saved message. An implementation choice. */
    static final long SAVED_WAIT_MS = 6000;
    /** Bounds the rows of chats that were left before their saved messages were read. */
    private static final int MAX_WAITING = 16;

    /** What can be sent besides text and has a row of its own. */
    enum Thing { PHOTO, VIDEO, GIF, VOICE, AUDIO, FILE, STICKER, LOCATION, ONCE_PHOTO, ONCE_VIDEO }

    /**
     * A new message of ours that its chat draws at the end until the saved row is on screen. In memory
     * only, like the request it belongs to. Confirmation makes a new one, so a drawn list shows it changed.
     */
    static final class Waiting {
        /** The message itself; for anything else its caption, which may be empty. */
        final String words;
        /** The message replied to, or null. */
        final String reply;
        /** What was sent instead of text, or null. The drawn list has the words for it. */
        final Thing thing;
        /** Wall-clock time of the press, for the row's time heading. */
        final long sentAtMs;
        /** 1 to {@link HoldToSize#LARGEST} for a quick reaction held to send larger, else 0: the size its saved message will have. */
        final int heldSize;
        private final long request, session, confirmedAt;
        private final String thread;
        private String savedAs;
        /** Whether the saved message has taken this row's place. */
        private boolean saved;

        private Waiting(String thread, long session, long request, String words, Thing thing, String reply,
                long sentAtMs, long confirmedAt, String savedAs, int heldSize) {
            this.thread = thread; this.session = session; this.request = request;
            this.words = words; this.thing = thing; this.reply = reply;
            this.sentAtMs = sentAtMs; this.confirmedAt = confirmedAt; this.savedAs = savedAs;
            this.heldSize = heldSize;
        }

        private Waiting confirmedAt(long now) {
            return new Waiting(thread, session, request, words, thing, reply, sentAtMs, now, savedAs, heldSize);
        }

        boolean confirmed() { return confirmedAt >= 0; }
    }

    static final class File {
        final String name, mime, caption;
        final byte[] bytes;
        /** A small picture of it, or for a voice note what {@link VoiceRecorder#shape} says of its sound. */
        final byte[] thumbnail;
        /** Set for one sent from disk, with {@code bytes} empty. Its maker lets go of it. */
        final MediaData large;
        final boolean sticker;
        /** A converted GIF: {@code mime} must be video/mp4, and the receiver plays it as a looping GIF. */
        final boolean gif;
        /** An audio upload marked as push-to-talk in its encrypted message. */
        final boolean voiceNote;
        /** To be opened once by the receiver: an encrypted photo or video without a caption. */
        final boolean once;
        final int width, height;
        File(String name, String mime, byte[] bytes, boolean sticker, int width, int height, byte[] thumbnail) {
            this(name, mime, bytes, sticker, false, false, width, height, thumbnail);
        }
        File(String name, String mime, byte[] bytes, boolean sticker, boolean gif, int width, int height, byte[] thumbnail) {
            this(name, mime, bytes, sticker, gif, false, width, height, thumbnail);
        }
        File(String name, String mime, byte[] bytes, boolean sticker, boolean gif, boolean voiceNote,
                int width, int height, byte[] thumbnail) {
            this(name, mime, bytes, sticker, gif, voiceNote, width, height, thumbnail, "", null, false);
        }
        /** One sent from disk. */
        File(String name, String mime, MediaData large, int width, int height, byte[] thumbnail) {
            this(name, mime, new byte[0], false, false, false, width, height, thumbnail, "", large, false);
        }
        private File(String name, String mime, byte[] bytes, boolean sticker, boolean gif, boolean voiceNote,
                int width, int height, byte[] thumbnail, String caption, MediaData large, boolean once) {
            this.once = once;
            this.name = name; this.mime = mime; this.bytes = bytes; this.sticker = sticker;
            this.large = large;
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
            return new File(name, mime, bytes, sticker, gif, voiceNote, width, height, thumbnail, words, large, once);
        }

        /** Whether "View once" can be asked for this one. */
        boolean mayBeOnce() {
            return !sticker && !gif && !voiceNote && ("image/jpeg".equals(mime) || "image/png".equals(mime)
                    || "image/webp".equals(mime) || "video/mp4".equals(mime));
        }

        /** The same buffers, to be opened once and with no caption; null where that cannot be asked. */
        File once() {
            return mayBeOnce()
                    ? new File(name, mime, bytes, false, false, false, width, height, thumbnail, "", large, true) : null;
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

        /** {@link #send} for a held quick reaction, drawn larger. Plain chats only. */
        default long large(String thread, Kind kind, String emoji, int size) { return 0; }

        default long reply(String thread, Kind kind, String target, String text) { return 0; }

        /** One text with mentions; {@code target} is the message replied to, or null. */
        default long mention(String thread, Kind kind, String target, String text, String[] ids, int[] spans) { return 0; }

        default long sticker(String thread, String source, String id, long expected) { return 0; }

        /** Hands one sticker of a pack or a search, by its ID, to the session once, for a plain chat. */
        default long listedSticker(String thread, long sticker) { return 0; }

        default long sendFile(String thread, Kind kind, File file) { return 0; }

        /** Hands where the person is to the session once, for an encrypted chat. 0 means nothing was queued. */
        default long location(String thread, double latitude, double longitude) { return 0; }
        default long bump(String thread, String messageId) { return 0; }

        /** Bytes sent and in all of a large upload that is not settled, else null. */
        default long[] progress(long request) { return null; }

        /** Hands one reaction (an empty emoji removes it) to the session once. 0 means refused and nothing was queued. */
        default long react(String thread, Kind kind, String messageId, String emoji) { return 0; }

        /** Edits one of the account's own messages once, replacing its text. 0 means refused and nothing was queued. */
        default long edit(String thread, Kind kind, String messageId, String newText) { return 0; }

        /** Unsends (deletes for everyone) one of the account's own messages once. 0 means refused and nothing was queued. */
        default long unsend(String thread, Kind kind, String messageId) { return 0; }

        /**
         * The inbox ID of the message a request made on {@code session} is saved as, or null. It is
         * known before that message can be read from the inbox.
         */
        default String savedAs(long session, long request) { return null; }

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
     * A terminal result drops the text unless delivery was conclusively ruled out;
     * a confirmed message's words stay in its row until the saved one is shown or given up on. */
    static final class Tracking {
        long sentOn;
        private long request, route;
        private String thread, line = "", pendingText, reply;
        private Kind kind;
        private boolean unknown, confirmed;
        /** Rows still waiting for their saved messages, oldest first. */
        private final List<Waiting> waiting = new ArrayList<>();
        /** The row of the request {@code line} is about, or null when it has none. */
        private Waiting row;
        /** Whether {@code line} only says how far a send got: on its way, or sent. */
        private boolean progress;
        /** The progress words of the newest send that a screen reader was last given. */
        private String heard;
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
    /** Whether the open chat draws its waiting rows now. */
    private boolean drawn;
    /** Times the wait for a saved message; replaced by tests. */
    LongSupplier clock = () -> System.nanoTime() / 1_000_000L;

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

    /** Whether {@code target} is the open conversation, connected or not and however often it was checked again. */
    boolean shows(String target) { return target != null && target.equals(threadId); }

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

    /** The number of the request in flight, or 0. */
    long request() { return tracked.request; }

    /** What the session knows of one request, for whoever sends several in turn. */
    Outcome outcome(long request) { return sender == null ? null : sender.outcome(request); }

    /** Whether the session can still report. */
    boolean live() { return sender != null && sender.live(); }

    /** Whether a request is waiting for the session to say how it ended. */
    boolean sending() { return tracked.request != 0; }

    /**
     * The rows to draw at the end of the open chat, oldest first. {@code shows} says whether the chat
     * now shows the saved message of an ID; such a row is done with. Call it only with a read page.
     */
    List<Waiting> waiting(Predicate<String> shows) {
        if (threadId == null) return Collections.emptyList();
        name();
        List<Waiting> found = new ArrayList<>();
        for (Iterator<Waiting> all = tracked.waiting.iterator(); all.hasNext();) {
            Waiting row = all.next();
            if (!row.thread.equals(threadId)) continue;
            if (row.savedAs != null && shows.test(row.savedAs)) {
                row.saved = true;
                all.remove();
            } else found.add(row);
        }
        return found;
    }

    /** Learns which saved message each row will be, before a page is compared with them. */
    private void name() {
        for (Waiting row : tracked.waiting) {
            if (row.savedAs == null) row.savedAs = sender.savedAs(row.session, row.request);
        }
    }

    /** Milliseconds until a confirmed row of the open chat gives up, or -1 when none waits. */
    long nextExpiry() {
        long next = -1;
        for (Waiting row : tracked.waiting) {
            if (!row.confirmed() || !row.thread.equals(threadId)) continue;
            long left = Math.max(0, row.confirmedAt + SAVED_WAIT_MS - clock.getAsLong());
            next = next < 0 ? left : Math.min(next, left);
        }
        return next;
    }

    /** Drops the rows of the open chat that were confirmed and whose saved message did not come in time. */
    void expire() {
        boolean dropped = false;
        for (Iterator<Waiting> all = tracked.waiting.iterator(); all.hasNext();) {
            Waiting row = all.next();
            if (row.confirmed() && row.thread.equals(threadId)
                    && clock.getAsLong() - row.confirmedAt >= SAVED_WAIT_MS) {
                all.remove();
                dropped = true;
            }
        }
        if (dropped) fire();
    }

    /** Says whether the chat on screen draws the waiting rows. True when that changed. */
    boolean drawn(boolean shown) {
        if (drawn == shown) return false;
        drawn = shown;
        return true;
    }

    /** How far the newest send into the open chat got, in the line's words; empty once it ended any other way. */
    String progress() {
        return tracked.progress && threadId != null && threadId.equals(tracked.thread) ? tracked.line : "";
    }

    /** Whether the chat itself shows that progress, so that the line does not write it and move the list. */
    boolean quiet() {
        Waiting row = tracked.row;
        return !progress().isEmpty() && row != null && (row.saved || drawn && tracked.waiting.contains(row));
    }

    /** True the first time the current progress words are to reach a screen reader, by any route. */
    boolean hear() {
        String words = progress();
        if (words.isEmpty() || words.equals(tracked.heard)) return false;
        tracked.heard = words;
        return true;
    }

    /** The line under the text box for the open conversation: empty, or the state of its newest send. */
    String line() { return threadId != null && threadId.equals(tracked.thread) && !quiet() ? tracked.line : ""; }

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
     * {@link #submit} for a held quick reaction. Only into the plain chat it was held in; 0 sizes, other
     * chats and a bar that cannot send hand nothing over.
     */
    boolean submitLarge(String target, String emoji, int size) {
        if (!canSend() || !threadId.equals(target) || kind != Kind.PLAIN || !sender.allowed() || size < 1
                || size > HoldToSize.LARGEST || emoji == null || emoji.isEmpty()) return false;
        return accepted(sender.large(target, kind, emoji, size), emoji, null, null, null, size);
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
        return accepted(sender.sticker(target, source, id, expected), null, null, Thing.STICKER, "");
    }

    boolean submitListedSticker(String target, long sticker) {
        if (!canReact(target) || kind != Kind.PLAIN || sticker <= 0) return false;
        return accepted(sender.listedSticker(target, sticker), null, null, Thing.STICKER, "");
    }

    boolean submitFile(String target, File file) {
        if (!canSend() || !threadId.equals(target) || !sender.allowed()
                || file == null || !sized(file)
                || file.sticker && !"image/webp".equals(file.mime)
                || file.gif && (kind != Kind.ENCRYPTED || file.sticker || !"video/mp4".equals(file.mime))
                || file.voiceNote && (file.sticker || file.gif || !("audio/ogg; codecs=opus".equals(file.mime) || "audio/mp4".equals(file.mime)))
                || kind == Kind.ENCRYPTED && "image/gif".equals(file.mime)
                || file.once && (kind != Kind.ENCRYPTED || !file.mayBeOnce() || !file.caption.isEmpty())) return false;
        return accepted(sender.sendFile(target, kind, file), null, null, thing(file), file.caption);
    }

    /**
     * Where the person is, after they confirmed it: one request, on the same terms as a text, and only into an
     * encrypted chat.
     */
    boolean submitLocation(String target, double latitude, double longitude) {
        if (!canReact(target) || kind != Kind.ENCRYPTED || !LocationShare.valid(latitude, longitude)) return false;
        return accepted(sender.location(target, latitude, longitude), null, null, Thing.LOCATION, "");
    }

    /** Whether a message of {@code target} can be bumped now: only encrypted chats have it. */
    boolean canBump(String target) { return canReact(target) && kind == Kind.ENCRYPTED; }

    /** One bump, one request, on the same terms as a reaction. */
    boolean submitBump(String target, String messageId) {
        if (!canBump(target) || messageId == null || messageId.isEmpty()) return false;
        return accepted(sender.bump(target, messageId), null);
    }

    /** Within what fits in memory, or for one sent from disk within its route's limit. */
    private boolean sized(File file) {
        if (file.large == null)
            return file.bytes != null && file.bytes.length > 0 && file.bytes.length <= AttachmentInput.LIMIT;
        return file.large.length() > 0 && file.large.length() <= LargeAttachment.limit(kind == Kind.ENCRYPTED)
                && !file.sticker && !file.gif && !file.voiceNote && LargeAttachment.takes(file.mime);
    }

    private static Thing thing(File file) {
        if (file.once) return file.mime.startsWith("video/") ? Thing.ONCE_VIDEO : Thing.ONCE_PHOTO;
        return file.sticker ? Thing.STICKER : file.voiceNote ? Thing.VOICE : file.gif ? Thing.GIF
                : file.mime.startsWith("image/") ? Thing.PHOTO
                : file.mime.startsWith("video/") ? Thing.VIDEO
                : file.mime.startsWith("audio/") ? Thing.AUDIO : Thing.FILE;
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
        return accepted(id, text, reply, null, null);
    }

    /** {@code text} goes back to the box if it never left. {@code thing} is what has a row and no text. */
    private boolean accepted(long id, String text, String reply, Thing thing, String caption) {
        return accepted(id, text, reply, thing, caption, 0);
    }

    /** {@code heldSize} is the size of a held quick reaction, which its row is drawn at from the start. */
    private boolean accepted(long id, String text, String reply, Thing thing, String caption, int heldSize) {
        tracked.thread = threadId;
        tracked.unknown = tracked.confirmed = tracked.progress = false;
        tracked.row = null;
        tracked.heard = null;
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
        tracked.progress = true;
        String words = text != null ? text : caption;
        if (words != null) {
            tracked.row = new Waiting(threadId, checkedConnection, id, words, thing, reply,
                    System.currentTimeMillis(), -1, null, heldSize);
            tracked.waiting.add(tracked.row);
            if (tracked.waiting.size() > MAX_WAITING) tracked.waiting.remove(0);
        }
        fire();
        return true;
    }

    /** Looks for news about the request in flight. Call it whenever the session's status may have changed. */
    void refresh() {
        if (sender == null) return;
        name();
        if (!sending()) return;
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
        tracked.progress = "confirmed".equals(state);
        Waiting row = tracked.row;
        int at = row == null ? -1 : tracked.waiting.indexOf(row);
        if (tracked.progress && at >= 0) {
            tracked.row = row.confirmedAt(clock.getAsLong());
            tracked.waiting.set(at, tracked.row);
        } else if (!tracked.progress && at >= 0) tracked.waiting.remove(at);
        tracked.unknown = "unconfirmed".equals(state);
        tracked.confirmed = "confirmed".equals(state);
        tracked.request = 0;
        tracked.pendingText = tracked.reply = null;
        fire();
    }

    private void fire() { changed.run(); }
}
