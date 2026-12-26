package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.Iterator;
import java.util.List;
import java.util.Objects;
import java.util.function.Consumer;
import java.util.function.LongSupplier;
import java.util.function.Predicate;

/**
 * What the compose bar of a chat is doing, with no Android types so a host test can drive it.
 *
 * <p>The rule that matters: one press of Send is one request, and a request is never repeated by this
 * class. Several may be on their way at once; the session sends them in the order they were pressed.
 * Nothing here resends, and a message whose delivery is not known is never offered again; the person is
 * told to look at their phone. Only text that provably never left (the session refused it, or it was not
 * sent) can be sent again, by hand: it returns to an empty box, or stays in the chat as an unsent row.
 */
final class NativeSendFlow {
    /** How long a confirmed row waits for its saved message. An implementation choice. */
    static final long SAVED_WAIT_MS = 6000;
    /** Bounds the rows of chats that were left before their saved messages were read. */
    private static final int MAX_WAITING = 16;
    /** How many requests may be on their way at once. The session has the same bound. */
    static final int MAX_JOBS = 16;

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
        /** Set for text that never left, with the route it was written for and the names in it. */
        private Kind unsent;
        private List<Mentions.Span> mentions = Collections.emptyList();
        private LinkDraft.Card card;
        /** A sticker's picture as the panel had it, or a photo's as it was picked, for the drawn list; or null. */
        Object picture;
        /** For a file: how far it is, and the ways to stop it and to try again. Null for all else. */
        Trip trip;
        /** The pictures it is sent together with and its place among them, or null and 0. */
        String set;
        int setIndex;
        /** Still being read or made smaller: the session does not know of it yet. */
        private Kind making;

        /** Whether the file is still being made ready. */
        boolean making() { return making != null; }

        private Waiting(String thread, long session, long request, String words, Thing thing, String reply,
                long sentAtMs, long confirmedAt, String savedAs, int heldSize) {
            this.thread = thread; this.session = session; this.request = request;
            this.words = words; this.thing = thing; this.reply = reply;
            this.sentAtMs = sentAtMs; this.confirmedAt = confirmedAt; this.savedAs = savedAs;
            this.heldSize = heldSize;
        }

        private Waiting confirmedAt(long now) {
            Waiting row = new Waiting(thread, session, request, words, thing, reply, sentAtMs, now, savedAs, heldSize);
            row.picture = picture;
            row.set = set;
            row.setIndex = setIndex;
            return row;
        }

        /** The same row for another stage of its file. */
        private Waiting stage(long session, long request, long sentAtMs) {
            Waiting row = new Waiting(thread, session, request, words, thing, reply, sentAtMs, -1, null, heldSize);
            row.picture = picture;
            row.trip = trip;
            row.set = set;
            row.setIndex = setIndex;
            return row;
        }

        private Waiting unsent(Job job) {
            Waiting row = new Waiting(thread, session, request, words, null, reply, sentAtMs, -1, null, heldSize);
            row.unsent = job.kind;
            row.mentions = job.mentions;
            row.card = job.card;
            return row;
        }

        boolean confirmed() { return confirmedAt >= 0; }

        /** Never left this phone. It stays until it is sent again or deleted by hand. */
        boolean unsent() { return unsent != null; }

        /**
         * It may have left after all: nothing said how it ended. Only the person sends it again, and it goes
         * when the chat turns out to hold it.
         */
        boolean unsure() { return unsure; }
        private boolean unsure;
    }

    /** A file on its way, from the press on: it is made ready, handed over and uploaded. Main thread. */
    interface Trip {
        /** How far it is, 0 to 1, or below 0 while that is not known. */
        float done();

        /** Whether it can still be taken back. */
        boolean stoppable();

        void stop();

        /** The person asked for one that never left to be sent again. {@code row} stands for it now. */
        void again(Waiting row);

        /** Its row is gone, or has been sent: nothing of it is needed any more. */
        void over();

        /** The pictures it is sent together with, as {@link File#set}, or null. */
        default String set() { return null; }
    }

    /** One request that has not ended. */
    private static final class Job {
        final long request, session, route;
        final String thread, text, reply;
        final Kind kind;
        List<Mentions.Span> mentions = Collections.emptyList();
        LinkDraft.Card card;
        Waiting row;
        /** The message this changes, for a reaction, edit, unsend or bump. */
        String about;

        Job(long request, long session, long route, String thread, Kind kind, String text, String reply) {
            this.request = request; this.session = session; this.route = route;
            this.thread = thread; this.kind = kind; this.text = text; this.reply = reply;
        }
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
        /** The message it answers, or null. */
        final String reply;
        /** The pictures it is sent together with, as "ID size index", or null. */
        final String set;
        final int width, height;
        File(String name, String mime, byte[] bytes, boolean sticker, int width, int height, byte[] thumbnail) {
            this(name, mime, bytes, sticker, false, false, width, height, thumbnail);
        }
        File(String name, String mime, byte[] bytes, boolean sticker, boolean gif, int width, int height, byte[] thumbnail) {
            this(name, mime, bytes, sticker, gif, false, width, height, thumbnail);
        }
        File(String name, String mime, byte[] bytes, boolean sticker, boolean gif, boolean voiceNote,
                int width, int height, byte[] thumbnail) {
            this(name, mime, bytes, sticker, gif, voiceNote, width, height, thumbnail, "", null, false, null, null);
        }
        /** One sent from disk. */
        File(String name, String mime, MediaData large, int width, int height, byte[] thumbnail) {
            this(name, mime, new byte[0], false, false, false, width, height, thumbnail, "", large, false, null, null);
        }
        private File(String name, String mime, byte[] bytes, boolean sticker, boolean gif, boolean voiceNote,
                int width, int height, byte[] thumbnail, String caption, MediaData large, boolean once, String reply,
                String set) {
            this.set = set;
            this.reply = reply;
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
            return new File(name, mime, bytes, sticker, gif, voiceNote, width, height, thumbnail, words, large, once, reply, set);
        }

        /** The same buffers as an answer to one message of the chat; null for none. */
        File answering(String message) {
            return new File(name, mime, bytes, sticker, gif, voiceNote, width, height, thumbnail, caption, large, once, message, set);
        }

        /** The same buffers as one of several pictures; null for one alone. */
        File among(String pictures) {
            return new File(name, mime, bytes, sticker, gif, voiceNote, width, height, thumbnail, caption, large, once, reply, pictures);
        }

        /** Whether "View once" can be asked for this one. */
        boolean mayBeOnce() {
            return !sticker && !gif && !voiceNote && ("image/jpeg".equals(mime) || "image/png".equals(mime)
                    || "image/webp".equals(mime) || "video/mp4".equals(mime));
        }

        /** The same buffers, to be opened once and with no caption; null where that cannot be asked. */
        File once() {
            return mayBeOnce()
                    ? new File(name, mime, bytes, false, false, false, width, height, thumbnail, "", large, true, reply, null) : null;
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

        /** {@link #send} for a text passed on from another message, which readers of an encrypted chat are told. */
        default long sendForwarded(String thread, Kind kind, String text) { return send(thread, kind, text); }

        /** {@link #sendFile} for a file passed on from another message, on the same terms. */
        default long sendFileForwarded(String thread, Kind kind, File file) { return sendFile(thread, kind, file); }

        /**
         * Passes a saved message on to a plain chat by its ID, once. Only a message of a plain chat can
         * be: any other ends as not sent. 0 means refused and nothing was queued.
         */
        default long forward(String thread, String messageId) { return 0; }

        default void typing(String thread, Kind kind, boolean active) {}

        /** {@link #send} for a held quick reaction, drawn larger. Plain chats only. */
        default long large(String thread, Kind kind, String emoji, int size) { return 0; }

        default long reply(String thread, Kind kind, String target, String text) { return 0; }

        /** One text with the card of a link in it, for an encrypted chat. {@code target} is the message replied to, or null. */
        default long linked(String thread, Kind kind, String target, String text, LinkDraft.Card card) {
            return target == null ? send(thread, kind, text) : reply(thread, kind, target, text);
        }

        /** One text with mentions; {@code target} is the message replied to, or null. */
        default long mention(String thread, Kind kind, String target, String text, String[] ids, int[] spans) { return 0; }

        /** {@code reply} is the message it answers, or null, here and below. */
        default long sticker(String thread, String source, String id, long expected, String reply) { return 0; }

        /** Hands one sticker of a pack or a search, by its ID, to the session once, for a plain chat. */
        default long listedSticker(String thread, long sticker, String reply) { return 0; }

        default long sendFile(String thread, Kind kind, File file) { return 0; }

        /** Hands where the person is to the session once, for an encrypted chat. 0 means nothing was queued. */
        default long location(String thread, double latitude, double longitude, String reply) { return 0; }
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

    /** One account's outstanding requests. Retained in memory only, with no Activity,
     * callbacks, media, or quoted content. There is deliberately no dispatch method.
     * A terminal result drops the text unless delivery was conclusively ruled out;
     * a confirmed message's words stay in its row until the saved one is shown or given up on. */
    static final class Tracking {
        long sentOn;
        /** What has not ended, in the order it was pressed. */
        private final List<Job> jobs = new ArrayList<>();
        /** The newest request, which {@code line} is about unless an earlier one of its run failed. */
        private long newest;
        private String thread, line = "";
        /** {@code trouble} keeps a failure written until a press with nothing else on its way. */
        private boolean unknown, confirmed, trouble;
        /** Rows still waiting for their saved messages, oldest first. */
        private final List<Waiting> waiting = new ArrayList<>();
        /** The row of the request {@code line} is about, or null when it has none. */
        private Waiting row;
        /** Whether {@code line} only says how far a send got: on its way, or sent. */
        private boolean progress;
        /** The progress words of the newest send that a screen reader was last given. */
        private String heard;
        /** The open chats that draw these rows. A file can be handed over with none open. */
        private final List<NativeSendFlow> open = new ArrayList<>();
    }

    private final Sender sender;
    private final Runnable changed;
    private final Tracking tracked;
    private String threadId, restore, restoreReply;
    private List<Mentions.Span> restoreMentions = Collections.emptyList();
    /** The unsent row to draw should {@link #restore} not fit in the box; null when the box still has the text. */
    private Waiting restoreRow;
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

    /** The same sends with no chat of its own, for what goes on after the chat was left. */
    NativeSendFlow apart() { return new NativeSendFlow(sender, null); }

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

    /** Whether the open conversation's connection can take a request now. */
    boolean online() {
        return visible() && !checking && sender != null && sender.allowed() && checkedConnection != 0
                && checkedConnection == sender.connection() && checkedRoutes >= 0
                && checkedRoutes == sender.routeRevision(threadId) && sender.online(kind);
    }

    /** Whether Send can be pressed. Earlier requests may still be on their way. */
    boolean canSend() { return tracked.jobs.size() < MAX_JOBS && online(); }

    long connection() { return canSend() && sender != null ? sender.connection() : 0; }

    /** Polling only triggers a new database read for a new session or changed directory. */
    boolean needsCheck(String thread) {
        return sender != null && sender.allowed() && sender.connection() != 0
                && (checkedConnection != sender.connection() || checkedRoutes < 0 || checkedRoutes != sender.routeRevision(thread));
    }

    /** The number of the newest request while it is on its way, or 0. */
    long request() {
        for (Job job : tracked.jobs) if (job.request == tracked.newest) return job.request;
        return 0;
    }

    /** What the session knows of one request, for whoever sends several in turn. */
    Outcome outcome(long request) { return sender == null ? null : sender.outcome(request); }

    /** Whether the session can still report. */
    boolean live() { return sender != null && sender.live(); }

    String openThread() { return threadId; }

    /** Whether any request is waiting for the session to say how it ended. */
    boolean sending() { return !tracked.jobs.isEmpty(); }

    /**
     * The rows to draw at the end of the open chat, oldest first. {@code shows} says whether the chat
     * now shows the saved message of an ID; such a row is done with. Call it only with a read page.
     */
    List<Waiting> waiting(Predicate<String> shows) { return waiting(shows, (id, picture) -> {}); }

    /** {@code passed} takes the picture of a row that is done with, for the saved message in its place. */
    List<Waiting> waiting(Predicate<String> shows, java.util.function.BiConsumer<String, Object> passed) {
        if (threadId == null) return Collections.emptyList();
        name();
        List<Waiting> found = new ArrayList<>();
        for (Iterator<Waiting> all = tracked.waiting.iterator(); all.hasNext();) {
            Waiting row = all.next();
            if (!row.thread.equals(threadId)) continue;
            if (row.savedAs != null && shows.test(row.savedAs)) {
                row.saved = true;
                if (row.picture != null) passed.accept(row.savedAs, row.picture);
                all.remove();
            } else found.add(row);
        }
        return found;
    }

    /** Lets go of messages nothing was known of, where the open chat holds them after all. */
    void arrived(Held held) {
        // The two times are of different clocks.
        tracked.waiting.removeIf(row -> row.unsure && row.thread.equals(threadId)
                && held.own(row.words, row.sentAtMs - CLOCKS_APART_MS));
    }

    /** Whether the open chat shows a message of the account with these words, from this time on. */
    interface Held { boolean own(String words, long sinceMs); }

    private static final long CLOCKS_APART_MS = 120_000;

    /** Learns which saved message each row will be, before a page is compared with them. */
    private void name() {
        for (Waiting row : tracked.waiting) {
            if (row.savedAs == null && !row.unsent() && !row.making()) row.savedAs = sender.savedAs(row.session, row.request);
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
        restoreRow = null;
        return text;
    }

    String takeRestoredReply() {
        String id = restoreReply;
        restoreReply = null;
        return id;
    }

    /** The names in the text of {@link #takeRestore}. Ask before it. */
    List<Mentions.Span> restoredMentions() { return restoreMentions; }

    /** The box has other text now, so what came back stays in the chat as an unsent row. */
    void parkRestore() {
        Waiting row = restoreRow;
        dropRestore();
        if (row == null) return;
        tracked.waiting.add(row);
        fire();
    }

    private void dropRestore() {
        restore = restoreReply = null;
        restoreMentions = Collections.emptyList();
        restoreRow = null;
    }

    /** The chat is left with text on its way back to the box: it waits there as an unsent row instead. */
    private void leaveRestore() {
        if (restoreRow != null) tracked.waiting.add(restoreRow);
        dropRestore();
    }

    /** Whether this unsent row can be sent now: only over the route it was written for. */
    boolean canRetry(Waiting row) {
        return row != null && row.unsent() && tracked.waiting.contains(row) && canSend()
                && row.thread.equals(threadId) && row.unsent == kind && (row.thing == null || row.trip != null);
    }

    /** The person asked for an unsent message to be sent again: one new request, on the terms of any press. */
    boolean retry(Waiting row) {
        if (!canRetry(row)) return false;
        if (row.trip != null) {
            tracked.waiting.remove(row);
            Waiting next = row.stage(checkedConnection, 0, System.currentTimeMillis());
            next.making = kind;
            tracked.waiting.add(next);
            settleLine();
            fire();
            next.trip.again(next);
            return true;
        }
        List<Mentions.Span> names = row.mentions;
        long id = !names.isEmpty()
                ? sender.mention(threadId, kind, row.reply, row.words, Mentions.ids(names), Mentions.pairs(names))
                : row.card != null ? sender.linked(threadId, kind, row.reply, row.words, row.card)
                : row.reply != null ? sender.reply(threadId, kind, row.reply, row.words)
                : row.heldSize > 0 ? sender.large(threadId, kind, row.words, row.heldSize)
                : sender.send(threadId, kind, row.words);
        // Refused: the row stays, so nothing has to go back to the box.
        if (id != 0) tracked.waiting.remove(row);
        return keep(row.card, accepted(id, id == 0 ? null : row.words, row.reply, null, null, row.heldSize, names));
    }

    /** The person gave up on an unsent message. */
    void discard(Waiting row) {
        if (row == null || !row.unsent() || !tracked.waiting.remove(row)) return;
        if (row.trip != null) {
            row.trip.over();
            settleLine();
        }
        fire();
    }

    /** What the line says of a file that did not go is over once its row is gone or tried again. */
    private void settleLine() {
        if (sending() || !Objects.equals(tracked.thread, threadId)) return;
        tracked.trouble = tracked.unknown = tracked.confirmed = false;
        tracked.row = null;
        tell("", false);
    }

    // ---- files --------------------------------------------------------------------------------------

    /**
     * A file was sent off into the open chat: its row is there from now on, while the file is still being made
     * ready. Null when nothing can be sent here now.
     */
    Waiting make(String target, Thing thing, String caption, String reply, Object picture, Trip trip) {
        if (!canReact(target)) return null;
        pauseTyping();
        leaveRestore();
        Waiting row = new Waiting(target, checkedConnection, 0, caption, thing, reply, System.currentTimeMillis(),
                -1, null, 0);
        row.picture = picture;
        row.trip = trip;
        String[] among = trip.set() == null ? null : trip.set().split(" ");
        if (among != null) {
            row.set = among[0];
            row.setIndex = Integer.parseInt(among[2]);
        }
        row.making = kind;
        tracked.waiting.add(row);
        fire();
        return row;
    }

    /** Whether the session can take a file for this row now. Its chat need not be open. */
    boolean takes(Waiting row) {
        return row.making != null && sender != null && sender.allowed() && sender.connection() != 0
                && sender.online(row.making) && tracked.jobs.size() < MAX_JOBS;
    }

    /** Whether this row still waits for its file. Not once it was stopped or the account signed out. */
    boolean wants(Waiting row) { return row.making != null && tracked.waiting.contains(row); }

    /** Hands over the file of a row: one request, whose row takes its place. Null when it was refused. */
    Waiting made(Waiting row, File file) {
        if (!wants(row) || !takes(row) || !fits(file, row.making)) return null;
        File answering = file.answering(row.reply);
        long id = sender.sendFile(row.thread, row.making, answering);
        if (id == 0) return null;
        if (!sending()) tracked.trouble = false;
        long session = sender.connection();
        for (Job old : new ArrayList<>(tracked.jobs)) if (old.session != session) finish(old, "unconfirmed", "session_ended", 0);
        Job job = new Job(id, session, sender.routeRevision(row.thread), row.thread, row.making, null, row.reply);
        job.row = row.stage(session, id, row.sentAtMs);
        int at = tracked.waiting.indexOf(row);
        if (at >= 0) tracked.waiting.set(at, job.row);
        tracked.jobs.add(job);
        tracked.newest = id;
        tracked.thread = row.thread;
        if (!tracked.trouble) {
            tracked.unknown = tracked.confirmed = false;
            tracked.row = job.row;
            tell(NativeE2eeText.sendState("queued", null, 0), true);
        }
        trimWaiting();
        fire();
        return job.row;
    }

    /** The request a row was handed over with, or 0. */
    long numbered(Waiting row) { return row.request; }

    /** The row with a better picture, in its place, or the same one when it is not there any more. */
    Waiting show(Waiting row, Object picture) {
        int at = tracked.waiting.indexOf(row);
        if (at < 0 || row.confirmed()) return row;
        Waiting better = row.stage(row.session, row.request, row.sentAtMs);
        better.picture = picture;
        better.making = row.making;
        better.unsent = row.unsent;
        better.savedAs = row.savedAs;
        tracked.waiting.set(at, better);
        for (Job job : tracked.jobs) if (job.row == row) job.row = better;
        if (tracked.row == row) tracked.row = better;
        fire();
        return better;
    }

    /** The file of a row could not be made ready or handed over: the row stays, to be tried again or let go. */
    void failed(Waiting row) {
        int at = tracked.waiting.indexOf(row);
        if (at < 0 || row.making == null) return;
        Waiting kept = row.stage(row.session, 0, row.sentAtMs);
        kept.unsent = row.making;
        tracked.waiting.set(at, kept);
        fire();
    }

    /** The person took a file back before it was handed over. */
    void stopped(Waiting row) {
        if (row.making == null || !tracked.waiting.remove(row)) return;
        row.trip.over();
        fire();
    }

    /** A conversation was opened. The bar appears only for an allowed conversation the session can send into. */
    void open(String thread) {
        pauseTyping();
        leaveRestore();
        generation++;
        if (!tracked.open.contains(this)) tracked.open.add(this);
        threadId = thread == null || thread.isEmpty() ? null : thread;
        kind = Kind.READ_ONLY;
        checking = false;
        checkedConnection = 0;
        if (threadId == null || sender == null || !sender.allowed()) { threadId = null; fire(); return; }
        checkRoute(threadId);
    }

    void recheck(String thread) {
        pauseTyping();
        leaveRestore();
        generation++;
        threadId = thread;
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
        tracked.open.remove(this);
        checking = false;
        threadId = null;
        kind = Kind.READ_ONLY;
        leaveRestore();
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

    /** {@link #submit(String, List)} with the card of a link in the text, or null. */
    boolean submit(String text, List<Mentions.Span> mentions, LinkDraft.Card card) {
        if (card == null || kind != Kind.ENCRYPTED || !mentions.isEmpty()) return submit(text, mentions);
        if (!canSend() || !sender.allowed() || text.trim().isEmpty()) return false;
        return keep(card, accepted(sender.linked(threadId, kind, null, text, card), text));
    }

    boolean submitReply(String target, String messageId, String text, List<Mentions.Span> mentions, LinkDraft.Card card) {
        if (card == null || kind != Kind.ENCRYPTED || !mentions.isEmpty()) return submitReply(target, messageId, text, mentions);
        if (!canReact(target) || messageId == null || messageId.isEmpty() || text.trim().isEmpty()) return false;
        return keep(card, accepted(sender.linked(target, kind, messageId, text, card), text, messageId));
    }

    /** Leaves the card with the request just accepted, should it have to be sent again. */
    private boolean keep(LinkDraft.Card card, boolean accepted) {
        if (accepted && card != null)
            for (Job job : tracked.jobs) if (job.request == tracked.newest && job.session == checkedConnection) job.card = card;
        return accepted;
    }

    /**
     * {@link #submit} for a held quick reaction. Only into the plain chat it was held in; 0 sizes, other
     * chats and a bar that cannot send hand nothing over.
     */
    boolean submitLarge(String target, String emoji, int size) {
        if (!canSend() || !threadId.equals(target) || kind != Kind.PLAIN || !sender.allowed() || size < 1
                || size > HoldToSize.LARGEST || emoji == null || emoji.isEmpty()) return false;
        return accepted(sender.large(target, kind, emoji, size), emoji, null, null, null, size, Collections.emptyList());
    }

    /**
     * {@link #submit} for text naming people. Names that are no longer exactly in the text refuse the
     * send; without any this is exactly the plain send.
     */
    boolean submit(String text, List<Mentions.Span> mentions) {
        if (mentions.isEmpty()) return submit(text);
        if (!canSend() || !sender.allowed() || !fits(text, mentions)) return false;
        return accepted(sender.mention(threadId, kind, null, text, Mentions.ids(mentions), Mentions.pairs(mentions)),
                text, null, null, null, 0, mentions);
    }

    boolean submitReply(String target, String messageId, String text, List<Mentions.Span> mentions) {
        if (mentions.isEmpty()) return submitReply(target, messageId, text);
        if (!canReact(target) || messageId == null || messageId.isEmpty() || !fits(text, mentions)) return false;
        return accepted(sender.mention(target, kind, messageId, text, Mentions.ids(mentions), Mentions.pairs(mentions)),
                text, messageId, null, null, 0, mentions);
    }

    private static boolean fits(String text, List<Mentions.Span> mentions) {
        return text != null && !text.trim().isEmpty() && Mentions.valid(text, mentions).size() == mentions.size();
    }

    boolean submitReply(String target, String messageId, String text) {
        if (!canReact(target) || messageId == null || messageId.isEmpty() || text == null || text.trim().isEmpty()) return false;
        return accepted(sender.reply(target, kind, messageId, text), text, messageId);
    }

    /** What the row of the sticker sent last shows until its saved message is there. */
    void showSent(Object picture) {
        Waiting row = tracked.waiting.isEmpty() ? null : tracked.waiting.get(tracked.waiting.size() - 1);
        if (row == null || row.thing != Thing.STICKER || !row.thread.equals(threadId)) return;
        row.picture = picture;
        fire();
    }

    boolean submitSticker(String target, String source, String id, long expected) {
        return submitSticker(target, source, id, expected, null);
    }

    /** {@code reply} is the message it answers, or null, here and below. */
    boolean submitSticker(String target, String source, String id, long expected, String reply) {
        if (!canReact(target) || kind != Kind.PLAIN || expected <= 0 || source == null || source.isEmpty()
                || id == null || id.isEmpty()) return false;
        return accepted(sender.sticker(target, source, id, expected, reply), null, reply, Thing.STICKER, "");
    }

    boolean submitListedSticker(String target, long sticker) { return submitListedSticker(target, sticker, null); }

    boolean submitListedSticker(String target, long sticker, String reply) {
        if (!canReact(target) || kind != Kind.PLAIN || sticker <= 0) return false;
        return accepted(sender.listedSticker(target, sticker, reply), null, reply, Thing.STICKER, "");
    }

    boolean submitFile(String target, File file) {
        if (!canSend() || !threadId.equals(target) || !sender.allowed() || !fits(file, kind)) return false;
        return accepted(sender.sendFile(target, kind, file), null, file.reply, thing(file), file.caption);
    }

    /** Whether a chat of this kind takes the file as it is. */
    private static boolean fits(File file, Kind kind) {
        return !(file == null || !sized(file, kind)
                || file.sticker && !"image/webp".equals(file.mime)
                || file.gif && (kind != Kind.ENCRYPTED || file.sticker || !"video/mp4".equals(file.mime))
                || file.voiceNote && (file.sticker || file.gif || !("audio/ogg; codecs=opus".equals(file.mime) || "audio/mp4".equals(file.mime)))
                || kind == Kind.ENCRYPTED && "image/gif".equals(file.mime)
                || file.once && (kind != Kind.ENCRYPTED || !file.mayBeOnce() || !file.caption.isEmpty()));
    }

    /**
     * Where the person is, after they confirmed it: one request, on the same terms as a text, and only into an
     * encrypted chat.
     */
    boolean submitLocation(String target, double latitude, double longitude) {
        return submitLocation(target, latitude, longitude, null);
    }

    boolean submitLocation(String target, double latitude, double longitude, String reply) {
        if (!canReact(target) || kind != Kind.ENCRYPTED || !LocationShare.valid(latitude, longitude)) return false;
        return accepted(sender.location(target, latitude, longitude, reply), null, reply, Thing.LOCATION, "");
    }

    /** Whether a message of {@code target} can be bumped now: only encrypted chats have it. */
    boolean canBump(String target) { return canReact(target) && kind == Kind.ENCRYPTED; }

    /** One bump, one request, on the same terms as a reaction. */
    boolean submitBump(String target, String messageId) {
        if (!canBump(target) || messageId == null || messageId.isEmpty() || changing(messageId)) return false;
        return acceptedFor(messageId, sender.bump(target, messageId));
    }

    /** Within what fits in memory, or for one sent from disk within its route's limit. */
    private static boolean sized(File file, Kind kind) {
        if (file.large == null)
            return file.bytes != null && file.bytes.length > 0 && file.bytes.length <= AttachmentInput.LIMIT;
        return file.large.length() > 0 && file.large.length() <= LargeAttachment.limit(kind == Kind.ENCRYPTED)
                && !file.sticker && !file.gif && !file.voiceNote && LargeAttachment.takes(file.mime);
    }

    static Thing thing(File file) {
        if (file.once) return file.mime.startsWith("video/") ? Thing.ONCE_VIDEO : Thing.ONCE_PHOTO;
        return file.sticker ? Thing.STICKER : file.voiceNote ? Thing.VOICE : file.gif ? Thing.GIF
                : file.mime.startsWith("image/") ? Thing.PHOTO
                : file.mime.startsWith("video/") ? Thing.VIDEO
                : file.mime.startsWith("audio/") ? Thing.AUDIO : Thing.FILE;
    }

    /** Whether a reaction can be sent into the open conversation now. */
    boolean canReact(String target) {
        return canSend() && reaches(target);
    }

    /** Whether {@code target} is the open chat and can be sent into, now or once an earlier send is answered. */
    boolean reaches(String target) {
        return online() && threadId.equals(target) && sender != null && sender.allowed();
    }

    /**
     * One reaction, one request, on the same terms as a text: the switch on, the session
     * takes it or refuses it, and it is never repeated. An empty
     * {@code emoji} removes the person's reaction.
     */
    boolean submitReaction(String target, String messageId, String emoji) {
        if (!canReact(target) || messageId == null || messageId.isEmpty() || emoji == null || changing(messageId)) return false;
        return acceptedFor(messageId, sender.react(target, kind, messageId, emoji));
    }

    /** Whether an edit or an unsend can be requested for this conversation. */
    boolean canModify(String target) {
        return canReact(target);
    }

    /**
     * One edit, one request, on the same terms as a reaction: the switch on, the session takes it
     * or refuses it, and it is never repeated. The new text must be usable; its length bound is the send bound, checked by the session. Whether the target is really the person's own
     * message in this thread is checked by the session before anything goes out.
     */
    boolean submitEdit(String target, String messageId, String newText) {
        if (!canModify(target) || messageId == null || messageId.isEmpty() || newText == null || newText.trim().isEmpty()
                || changing(messageId)) return false;
        return acceptedFor(messageId, sender.edit(target, kind, messageId, newText));
    }

    /** One unsend, one request, on the same terms as {@link #submitEdit}. Never repeated. */
    boolean submitUnsend(String target, String messageId) {
        if (!canModify(target) || messageId == null || messageId.isEmpty() || changing(messageId)) return false;
        return acceptedFor(messageId, sender.unsend(target, kind, messageId));
    }

    private boolean accepted(long id, String text) {
        return accepted(id, text, null);
    }

    /** Whether something is on its way for this message already: another tap on it is the same tap. */
    private boolean changing(String messageId) {
        for (Job job : tracked.jobs) if (messageId.equals(job.about) && job.thread.equals(threadId)) return true;
        return false;
    }

    private boolean acceptedFor(String messageId, long id) {
        if (!accepted(id, null)) return false;
        tracked.jobs.get(tracked.jobs.size() - 1).about = messageId;
        return true;
    }

    private boolean accepted(long id, String text, String reply) {
        return accepted(id, text, reply, null, null);
    }

    /** {@code text} goes back to the box if it never left. {@code thing} is what has a row and no text. */
    private boolean accepted(long id, String text, String reply, Thing thing, String caption) {
        return accepted(id, text, reply, thing, caption, 0, Collections.emptyList());
    }

    /** {@code heldSize} is the size of a held quick reaction, which its row is drawn at from the start. */
    private boolean accepted(long id, String text, String reply, Thing thing, String caption, int heldSize,
            List<Mentions.Span> mentions) {
        // A failure among messages sent in a row stays written while others are still on their way.
        if (!sending()) tracked.trouble = false;
        // Requests of an ended session cannot report any more, and its numbers may come again.
        for (Job old : new ArrayList<>(tracked.jobs))
            if (id != 0 && old.session != checkedConnection) finish(old, "unconfirmed", "session_ended", 0);
        if (!Objects.equals(tracked.thread, threadId)) tracked.trouble = false;
        tracked.thread = threadId;
        if (id == 0) {
            leaveRestore();
            restore = text;
            restoreReply = reply;
            restoreMentions = mentions;
            tell("Not sent. The connection is not ready, or the message was refused.", false);
            tracked.unknown = tracked.confirmed = false;
            tracked.row = null;
            fire();
            return false;
        }
        pauseTyping();
        leaveRestore();
        Job job = new Job(id, checkedConnection, checkedRoutes, threadId, kind, text, reply);
        job.mentions = mentions;
        tracked.jobs.add(job);
        tracked.newest = id;
        String words = text != null ? text : caption;
        if (words != null) {
            job.row = new Waiting(threadId, checkedConnection, id, words, thing, reply,
                    System.currentTimeMillis(), -1, null, heldSize);
            tracked.waiting.add(job.row);
            trimWaiting();
        }
        if (!tracked.trouble) {
            tracked.unknown = tracked.confirmed = false;
            tracked.row = job.row;
            tell(NativeE2eeText.sendState("queued", null, 0), true);
        }
        fire();
        return true;
    }

    /** Writes a line; {@code progress} when it only says how far the newest send got. */
    private void tell(String line, boolean progress) {
        tracked.line = line;
        tracked.progress = progress;
        tracked.heard = null;
    }

    /** Forgets the oldest rows of messages that left. Unsent ones are the only copy of their text. */
    private void trimWaiting() {
        int over = -MAX_WAITING;
        for (Waiting row : tracked.waiting) if (!row.unsent() && !row.making()) over++;
        for (Iterator<Waiting> all = tracked.waiting.iterator(); over > 0 && all.hasNext();) {
            Waiting row = all.next();
            if (row.unsent() || row.making()) continue;
            all.remove();
            over--;
        }
    }

    /** Looks for news about the requests in flight. Call it whenever the session's status may have changed. */
    void refresh() {
        if (sender == null) return;
        name();
        for (Job job : new ArrayList<>(tracked.jobs)) refresh(job);
    }

    private void refresh(Job job) {
        Outcome outcome = sender.outcome(job.request);
        if (outcome == null || !sender.live() && !NativeE2eeText.sendIsFinal(outcome.state)) {
            if (!sender.live()) finish(job, "unconfirmed", "session_ended", 0);
            return;
        }
        if (NativeE2eeText.sendIsFinal(outcome.state)) {
            // Recreation may race the terminal result. Wait for the new route
            // check before returning any definitely unsent text.
            if ((NativeE2eeText.sendNotSent(outcome.state) || "rejected".equals(outcome.state)) && job.thread.equals(threadId) && checking
                    && sender.live()) return;
            finish(job, outcome.state, outcome.reason, outcome.code);
        } else if (job.request == tracked.newest && !tracked.trouble) {
            String next = NativeE2eeText.sendState(outcome.state, outcome.reason, outcome.code);
            if (!next.equals(tracked.line)) { tracked.line = next; fire(); }
        }
    }

    private void finish(Job job, String state, String reason, long code) {
        tracked.jobs.remove(job);
        boolean confirmed = "confirmed".equals(state);
        int at = job.row == null ? -1 : tracked.waiting.indexOf(job.row);
        Waiting row = job.row;
        if (confirmed && at >= 0) {
            row = job.row.confirmedAt(clock.getAsLong());
            if (job.row.trip != null) job.row.trip.over();
            tracked.waiting.set(at, row);
        } else if (!confirmed) {
            if (at >= 0) tracked.waiting.remove(at);
            // Refused is as good as never sent: nobody got it.
            boolean never = NativeE2eeText.sendNotSent(state) || "rejected".equals(state);
            if (row != null && row.trip != null) {
                if ("cancelled".equals(reason) && never) {
                    row.trip.over();
                    if (job.request == tracked.newest && !tracked.trouble) {
                        tracked.row = null;
                        tell("", false);
                    }
                    fire();
                    return;
                }
                if (never && !row.saved) {
                    Waiting kept = row.stage(row.session, 0, row.sentAtMs);
                    kept.unsent = job.kind;
                    tracked.waiting.add(at < 0 ? tracked.waiting.size() : at, kept);
                } else row.trip.over();
            } else if (job.text == null || job.row == null || job.row.saved) { }
            else if (never) giveBack(job, at);
            else {
                Waiting kept = job.row.unsent(job);
                kept.unsure = true;
                kept.savedAs = job.row.savedAs;
                tracked.waiting.add(at < 0 ? tracked.waiting.size() : at, kept);
            }
        }
        if (!confirmed) {
            // Written for its own chat, whichever send is the newest.
            boolean uncertain = "unconfirmed".equals(state);
            tracked.unknown = uncertain || tracked.trouble && tracked.unknown && job.thread.equals(tracked.thread);
            tracked.confirmed = false;
            tracked.trouble = true;
            tracked.thread = job.thread;
            tracked.row = null;
            tell(NativeE2eeText.sendState(state, reason, code), false);
        } else if (job.request == tracked.newest && !tracked.trouble) {
            tracked.confirmed = true;
            tracked.row = row;
            tracked.line = NativeE2eeText.sendState(state, reason, code);
            tracked.progress = true;
        }
        fire();
    }

    /** Text that never left: to the box when it is the only thing there is, else to a row in its place. */
    private void giveBack(Job job, int at) {
        Waiting row = job.row.unsent(job);
        boolean alone = !sending() && restoreRow == null && job.thread.equals(threadId) && kind == job.kind
                && job.route == sender.routeRevision(threadId);
        for (Waiting other : tracked.waiting) alone &= !other.unsent() || !other.thread.equals(threadId);
        if (alone) {
            restore = job.text;
            restoreReply = job.reply;
            restoreMentions = job.mentions;
            restoreRow = row;
        } else tracked.waiting.add(at < 0 ? tracked.waiting.size() : at, row);
    }

    private void fire() {
        changed.run();
        // A file handed over without a chat open, or from another screen, moves the rows of those that are.
        for (NativeSendFlow other : new ArrayList<>(tracked.open)) if (other != this) other.changed.run();
    }
}
