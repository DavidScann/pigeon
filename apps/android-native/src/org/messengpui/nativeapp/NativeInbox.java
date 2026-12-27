package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.Objects;
import java.util.WeakHashMap;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.Callable;
import java.util.concurrent.Future;
import java.util.concurrent.FutureTask;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.locks.ReentrantLock;

/**
 * Bounded asynchronous reader for the account-scoped local inbox database.
 * It is deliberately separate from {@link NativeDatabase}, which owns the
 * numeric sample-chat store and its writable session handles.
 */
final class NativeInbox {
    private static final int MAX_PATH_CHARS = 4096;
    private static final int MAX_IDENTIFIER_CHARS = 512;
    // Native code also checks the encoded byte length before opening the store.
    private static final int MAX_QUERY_CHARS = 512;
    private static final int MAX_CURSOR_CHARS = 4096;
    private static final int MAX_PAGE_SIZE = 100;

    static {
        System.loadLibrary("messenger_android");
    }

    // Serialize the application's SQLite calls on workers only. A read overlapping a
    // packet's rollback journal can be refused even when both are otherwise valid.
    // Fair ordering lets a queued writer make progress during sustained paging.
    static final ReentrantLock DATABASE = new ReentrantLock(true);

    private static final ThreadPoolExecutor IO = new ThreadPoolExecutor(
            1,
            1,
            15L,
            TimeUnit.SECONDS,
            new ArrayBlockingQueue<Runnable>(16),
            new ThreadFactory() {
                @Override
                public Thread newThread(Runnable task) {
                    Thread worker = new Thread(task, "messenger-inbox-reader");
                    worker.setDaemon(true);
                    return worker;
                }
            },
            new ThreadPoolExecutor.AbortPolicy());

    static {
        // JNI read optimizations may hold worker-local resources between requests.
        // Retire the last idle worker so those resources are released promptly.
        IO.allowCoreThreadTimeOut(true);
    }

    private NativeInbox() {}

    /** Process-local insert signals. A saved pane can keep its clock alive across recreation
     * without retaining an Activity. Subscribers keep their own Runnable alive until removal.
     * Only a writer with the same explicit file and owner can advance the clock. */
    static final class Changes {
        private static final WeakHashMap<Changes, Boolean> stores = new WeakHashMap<>();
        private final WeakHashMap<Runnable, Boolean> listeners = new WeakHashMap<>();
        private final String path, account;
        private volatile long revision;

        private Changes(String path, String account) {
            this.path = path;
            this.account = account;
        }

        private static Changes findLocked(String path, String account) {
            for (Changes signal : stores.keySet()) {
                if (Objects.equals(path, signal.path) && Objects.equals(account, signal.account)) {
                    return signal;
                }
            }
            return null;
        }

        static Changes observe(String path, String account, Runnable listener) {
            synchronized (stores) {
                Changes signal = findLocked(path, account);
                if (signal == null) {
                    signal = new Changes(path, account);
                    stores.put(signal, Boolean.TRUE);
                }
                signal.listeners.put(listener, Boolean.TRUE);
                return signal;
            }
        }

        long revision() { return revision; }

        void remove(Runnable listener) {
            synchronized (stores) {
                listeners.remove(listener);
            }
        }

        static void publish(String path, String account) {
            List<Runnable> pending;
            synchronized (stores) {
                Changes signal = findLocked(path, account);
                if (signal == null) return;
                signal.revision++;
                pending = new ArrayList<>(signal.listeners.keySet());
            }
            // Never hold the registry lock across UI dispatch. One closing subscriber cannot
            // change a committed write's outcome or prevent delivery to another subscriber.
            for (Runnable listener : pending) {
                try {
                    listener.run();
                } catch (RuntimeException | LinkageError ignored) {
                    // Leave the revision advanced for the next observer of this state.
                }
            }
        }
    }

    enum Error {
        NONE,
        INVALID_REQUEST,
        READ_FAILED,
        BUSY
    }

    /** Bounded local text attached only to a conversation head, never its received body. */
    static final class Preview {
        final long revision;
        final boolean draft;
        final int pendingCount;
        final String excerpt;

        Preview(long revision, boolean draft, int pendingCount, String excerpt) {
            this.revision = revision;
            this.draft = draft;
            this.pendingCount = pendingCount;
            this.excerpt = excerpt;
        }
    }

    /** Independent local choices. Revision zero means no choice has been made. */
    static final class Activity {
        static final int UNKNOWN = 0, READ = 1, UNREAD = 2;
        static final Activity EMPTY = new Activity(0, 0, 0, UNKNOWN);
        final long reactionRevision, readRevision;
        final int reaction, read;

        Activity(long reactionRevision, int reaction, long readRevision, int read) {
            this.reactionRevision = reactionRevision;
            this.reaction = reaction;
            this.readRevision = readRevision;
            this.read = read;
        }
    }

    /** Stored message kinds. The codes are those of messenger-core's {@code MessageKind}. */
    static final int KIND_TEXT = 0, KIND_IMAGE = 1, KIND_VIDEO = 2, KIND_VOICE = 3, KIND_AUDIO = 4,
            KIND_DOCUMENT = 5, KIND_STICKER = 6, KIND_OTHER = 7;
    /** A group event line of a history page, such as a new name. It is shown and nothing else. */
    static final int KIND_EVENT = 8;
    /** Messages this client knows only by their type: a line stands in for what they carry. Codes match Rust. */
    static final int KIND_VIEW_ONCE = 9, KIND_LOCATION = 10, KIND_LIVE_LOCATION = 11, KIND_CONTACT = 12,
            KIND_POLL = 13, KIND_INVITE = 14, KIND_CAMERA = 15;
    /** An encrypted video that plays as a GIF, for the words about it. A {@link Message} of it is a video. */
    static final int KIND_GIF = 16;
    /** An earlier message brought up again. Its reply is that message. */
    static final int KIND_BUMPED = 17;
    /** View-once media: openable once, openable twice, and used up. The row holds only these words. */
    static final int KIND_ONCE_PHOTO = 18, KIND_ONCE_VIDEO = 19, KIND_REPLAY_PHOTO = 20, KIND_REPLAY_VIDEO = 21,
            KIND_VIEWED_PHOTO = 22, KIND_VIEWED_VIDEO = 23;

    /** What stands for a message that was unsent for everyone when its sender has no name. Its text is gone. */
    static final String UNSENT_TEXT = "Message unsent";

    /** Immutable projection of one locally stored message. */
    static final class Message {
        final String id;
        final String threadId;
        final String senderId;
        final String body;
        final long timestampMs;
        final Preview preview;
        final Activity activity;
        /** Server-provided conversation name, set only on thread rows from web-session metadata. */
        final String title;
        /** True for an end-to-end encrypted thread row. Previews come from locally saved messages. */
        final boolean encrypted;
        /** Unread count including saved arrivals since a known read, or -1 when unknown. */
        final int unread;
        /** First incoming unread message ID, only on a chat row with enough saved history. */
        String firstUnread;
        /** The sender's saved contact name for a history row or thread preview, or null when unknown. */
        final String senderName;
        /** True for a thread row whose messages are saved here. An encrypted thread with saved messages is readable. */
        final boolean hasMessages;
        /** One of the {@code KIND_} codes. An attachment's body is its caption, or empty. */
        final int kind;
        /** True when the sender replaced the text after sending. */
        final boolean edited;
        /** True when the sender unsent the message: the row stays, its text is gone. */
        final boolean unsent;
        /** Saved reactions as a compact summary such as "❤️ 2  😂 1", or null for none. */
        final String reactions, myReaction;
        final NativeInboxCompose.Reply reply;
        /** A video that plays as a GIF, where its saved kind says so. */
        final boolean gif;
        /** Someone else has read this message of ours. */
        final boolean seen;
        /** Who read this message of ours in a group, as one line. Null anywhere else. */
        final String seenBy;
        /** Someone else's device has this message of ours. Set once by the reader. */
        boolean delivered;
        /** The chat is marked unread on this device. Set once by the reader, on a chat list row. */
        boolean marked;
        /** The chat is pinned to the top of the list. Set once by the reader, on a chat list row. */
        boolean chatPinned;
        /** The chat is muted for the whole account. Set once by the reader, on a chat list row. */
        boolean chatMuted;
        /** The last message is only a card, and the body its label. Set once by the reader, on a chat list row. */
        boolean cardOnly;
        /**
         * When the newest thing in the chat is someone's reaction to a message of ours: the emoji, their name or
         * empty, and the kind of the message. Set once by the reader, on a chat list row.
         */
        String[] reacted;
        /** ID and name pairs of those whose newest read message of ours is this one, or null. Set once by the reader. */
        String[] readers;
        /** How many such people there are beyond {@link #readers}. Set once by the reader. */
        int moreReaders;
        /** Offset and length pairs of the mentions in {@link #body}, or null. Set once by the reader. */
        int[] mentions;
        /** A poll announced by this event line, as {@code Polls.parse} reads it; set by the reader. */
        String[] poll;
        /** The link card or shared post under the message, or null. Set once by the reader. */
        LinkCard card;
        /** A saved row, or a server search match whose message is saved here or is not. */
        static final int SAVED_ROW = 0, MATCH_SAVED = 1, MATCH_ELSEWHERE = 2,
                /** A chat in which the server found messages. */ MATCH_CHAT = 3;
        /** One of those. A server match's body is a snippet, not the message. Set once by {@link ServerSearch}. */
        int serverMatch;
        /** On such a chat, how many messages match. */
        int matches;
        /** Listed by the server for a chat's media and not saved here. Set once by {@link ServerMedia}. */
        boolean unsaved;
        /** The chat's title on a match from the search of all chats, or null. Set once by the reader. */
        String chat;
        /** Pinned in its chat for everyone. Set once by the reader. */
        boolean pinned;
        /** 1 to {@link HoldToSize#LARGEST} for a quick reaction its sender held to send larger, else 0. Set once by the reader. */
        int hotEmoji;
        /** A shared place and a received poll's words, as {@link ReadableContent} reads them; else null. */
        String[] place, pollText;
        /** A received contact card, as {@link ReadableContent.Contact} reads it; else null. */
        String[] contact;
        /** Sent on from another chat. Set once by the reader. */
        boolean forwarded;
        /** Names the pictures it was sent together with, or null, and its place among them. Set once by the reader. */
        String set;
        int setIndex;
        /** For one of several pictures in a message: that message and which it is, as its session names it. */
        Message whole;
        long part;
        /** The heading of a reply to a story or a note, in the server's words, or null. Set once by the reader. */
        String replyLine;
        /** How many earlier texts of this edited message are saved. Set once by the reader. */
        int earlier;
        /** On a chat list row: what the newest message says is saved here. Set once by the reader. */
        boolean shownHere;

        Message(String id, String threadId, String senderId, String body, long timestampMs) {
            this(id, threadId, senderId, body, timestampMs, null);
        }

        Message(String id, String threadId, String senderId, String body, long timestampMs, Preview preview) {
            this(id, threadId, senderId, body, timestampMs, preview, Activity.EMPTY);
        }

        Message(String id, String threadId, String senderId, String body, long timestampMs, Preview preview,
                Activity activity) {
            this(id, threadId, senderId, body, timestampMs, preview, activity, null, false, -1);
        }

        Message(String id, String threadId, String senderId, String body, long timestampMs, Preview preview,
                Activity activity, String title, boolean encrypted, int unread) {
            this(id, threadId, senderId, body, timestampMs, preview, activity, title, encrypted, unread, null);
        }

        Message(String id, String threadId, String senderId, String body, long timestampMs, Preview preview,
                Activity activity, String title, boolean encrypted, int unread, String senderName) {
            this(id, threadId, senderId, body, timestampMs, preview, activity, title, encrypted, unread, senderName, false);
        }

        Message(String id, String threadId, String senderId, String body, long timestampMs, Preview preview,
                Activity activity, String title, boolean encrypted, int unread, String senderName, boolean hasMessages) {
            this(id, threadId, senderId, body, timestampMs, preview, activity, title, encrypted, unread, senderName,
                    hasMessages, KIND_TEXT, false, false, null);
        }

        /** A history row with the sender's name and what happened to the message after it arrived. */
        Message(String id, String threadId, String senderId, String body, long timestampMs, Preview preview,
                Activity activity, String title, boolean encrypted, int unread, String senderName, boolean hasMessages,
                int kind, boolean edited, boolean unsent, String reactions) {
            this(id, threadId, senderId, body, timestampMs, preview, activity, title, encrypted, unread,
                    senderName, hasMessages, kind, edited, unsent, reactions, null);
        }

        Message(String id, String threadId, String senderId, String body, long timestampMs, Preview preview,
                Activity activity, String title, boolean encrypted, int unread, String senderName, boolean hasMessages,
                int kind, boolean edited, boolean unsent, String reactions, NativeInboxCompose.Reply reply) {
            this(id, threadId, senderId, body, timestampMs, preview, activity, title, encrypted, unread,
                    senderName, hasMessages, kind, edited, unsent, reactions, reply, false);
        }

        Message(String id, String threadId, String senderId, String body, long timestampMs, Preview preview,
                Activity activity, String title, boolean encrypted, int unread, String senderName, boolean hasMessages,
                int kind, boolean edited, boolean unsent, String reactions, NativeInboxCompose.Reply reply, boolean seen) {
            this(id, threadId, senderId, body, timestampMs, preview, activity, title, encrypted, unread, senderName,
                    hasMessages, kind, edited, unsent, reactions, reply, seen, null);
        }

        Message(String id, String threadId, String senderId, String body, long timestampMs, Preview preview,
                Activity activity, String title, boolean encrypted, int unread, String senderName, boolean hasMessages,
                int kind, boolean edited, boolean unsent, String reactions, NativeInboxCompose.Reply reply, boolean seen,
                String myReaction) {
            this(id, threadId, senderId, body, timestampMs, preview, activity, title, encrypted, unread, senderName,
                    hasMessages, kind, edited, unsent, reactions, reply, seen, myReaction, null);
        }

        Message(String id, String threadId, String senderId, String body, long timestampMs, Preview preview,
                Activity activity, String title, boolean encrypted, int unread, String senderName, boolean hasMessages,
                int kind, boolean edited, boolean unsent, String reactions, NativeInboxCompose.Reply reply, boolean seen,
                String myReaction, String seenBy) {
            this.seenBy = unsent || seenBy == null || seenBy.isEmpty() ? null : seenBy;
            this.myReaction = unsent || myReaction == null || myReaction.isEmpty() ? null : myReaction;
            this.reply = unsent ? null : reply;
            this.seen = seen && !unsent;
            this.hasMessages = hasMessages;
            this.gif = kind == KIND_GIF;
            this.kind = gif ? KIND_VIDEO : kind;
            this.edited = edited;
            this.unsent = unsent;
            this.reactions = reactions == null || reactions.isEmpty() ? null : reactions;
            this.id = id;
            this.threadId = threadId;
            this.senderId = senderId;
            this.body = body;
            this.timestampMs = timestampMs;
            this.preview = preview;
            this.activity = activity == null ? Activity.EMPTY : activity;
            this.title = title;
            this.encrypted = encrypted;
            this.unread = unread;
            this.senderName = senderName;
        }

        /** A row of the shared media screen: what the viewer and the jump to it need. */
        Message(String id, String threadId, String senderId, String body, long timestampMs, int kind) {
            this(id, threadId, senderId, body, timestampMs, null, Activity.EMPTY, null, false, -1, null, false,
                    kind, false, false, null);
        }

        boolean event() { return kind == KIND_EVENT; }

        /** The sender's name when known, else the numeric sender ID. */
        String sender() {
            return personName(senderName, senderId);
        }

        /** For a person whose name is not saved. The wording is in Messenger. */
        static final String NAMELESS = "Facebook user";

        /** A name to show for a person. An account number is never one; the local demo's IDs are words, and are. */
        static String personName(String name, String id) {
            String known = name == null ? "" : name.trim();
            if (!known.isEmpty()) return known;
            boolean number = true;
            for (int i = 0; i < id.length() && number; i++) number = id.charAt(i) >= '0' && id.charAt(i) <= '9';
            return number ? NAMELESS : id;
        }

        /**
         * The line shown for an attachment of this kind, or null for text. It lives here, not on the outer
         * class, so showing a message never loads the native library.
         */
        static String placeholder(int kind) {
            switch (kind) {
                case KIND_IMAGE: return "📷 Photo";
                case KIND_VIDEO: return "🎥 Video";
                case KIND_GIF: return "GIF";
                case KIND_VOICE: return "🎤 Voice message";
                case KIND_AUDIO: return "🎵 Audio";
                case KIND_DOCUMENT: return "📄 File";
                case KIND_STICKER: return "Sticker";
                case KIND_OTHER: return "📎 Attachment";
                // The same words as Rust's `unshown_line`: saved rows and notifications say one thing.
                case KIND_VIEW_ONCE: return "Sent a view-once photo or video. Open Messenger to see it.";
                case KIND_LOCATION: return "Shared a location. Open Messenger to see it.";
                case KIND_LIVE_LOCATION: return "Shared a live location. Open Messenger to see it.";
                case KIND_CONTACT: return "Shared contact details. Open Messenger to see them.";
                case KIND_POLL: return "Created a poll. Open Messenger to see it.";
                case KIND_INVITE: return "Sent a group invite. Open Messenger to see it.";
                case KIND_CAMERA: return "Sent a photo or video. Open Messenger to see it.";
                case KIND_BUMPED: return "Bumped a message.";
                case KIND_ONCE_PHOTO: case KIND_REPLAY_PHOTO: return "▶\uFE0E View photo";
                case KIND_ONCE_VIDEO: case KIND_REPLAY_VIDEO: return "▶\uFE0E View video";
                case KIND_VIEWED_PHOTO: return "View once photo, viewed";
                case KIND_VIEWED_VIDEO: return "View once video, viewed";
                default: return null;
            }
        }

        /** The line for a message of this kind whose content is saved and shown here, as Rust's `shown_line`. */
        static String shownLine(int kind) {
            switch (kind) {
                case KIND_LOCATION: return "Shared a location.";
                case KIND_LIVE_LOCATION: return "Shared a live location.";
                case KIND_POLL: return "Created a poll.";
                case KIND_CONTACT: return "Shared contact details.";
                default: return null;
            }
        }

        /** A notification's words for a saved message: {@code body} is what the native reader gave. */
        static String noticeText(int kind, String body) {
            String label = placeholder(kind);
            if (label == null) return body;
            if (body == null || body.isEmpty()) return label;
            // For a kind known only by a line, the reader's text already is that line, or the typed words.
            return unshown(kind) ? body : label + " · " + body;
        }

        /** Whether a row of this kind is only a line about what came: nothing in it to copy, send on or open. */
        static boolean unshown(int kind) {
            return kind >= KIND_VIEW_ONCE && kind <= KIND_CAMERA || kind >= KIND_BUMPED && kind <= KIND_VIEWED_VIDEO;
        }

        /** Whether someone else's row of this kind can still be opened. */
        static boolean opensOnce(int kind) {
            return kind >= KIND_ONCE_PHOTO && kind <= KIND_REPLAY_VIDEO;
        }

        /** The notice in place of a message unsent for everyone. Never names a sender by ID. */
        String unsentNotice(boolean mine) {
            if (mine) return "You unsent a message";
            String name = senderName == null ? "" : senderName.trim();
            return name.isEmpty() ? UNSENT_TEXT : name + " unsent a message";
        }

        /** "Reacted 😆 to your photo", for a notification and the chat list. */
        static String reactedWords(String emoji, int kind) {
            return "Reacted " + emoji + " to your " + reactedTo(kind);
        }

        private static String reactedTo(int kind) {
            switch (kind) {
                case KIND_IMAGE: return "photo";
                case KIND_VIDEO: return "video";
                case KIND_GIF: return "GIF";
                case KIND_VOICE:
                case KIND_AUDIO: return "audio";
                case KIND_DOCUMENT: return "file";
                case KIND_STICKER: return "sticker";
                default: return "message";
            }
        }

        /**
         * The line for an attachment without a caption, or null where the placeholder says it better
         * (text, audio files and unknown codes).
         *
         * @param who "You", a sender's name, or null where the chat's own title already names them
         */
        static String sentLine(int kind, String who) {
            String thing;
            switch (kind) {
                case KIND_ONCE_PHOTO: case KIND_REPLAY_PHOTO: case KIND_VIEWED_PHOTO:
                case KIND_IMAGE: thing = "a photo"; break;
                case KIND_ONCE_VIDEO: case KIND_REPLAY_VIDEO: case KIND_VIEWED_VIDEO:
                case KIND_VIDEO: thing = "a video"; break;
                case KIND_GIF: thing = "a GIF"; break;
                case KIND_VOICE: thing = "a voice message"; break;
                case KIND_DOCUMENT: thing = "a file"; break;
                case KIND_STICKER: thing = "a sticker"; break;
                case KIND_OTHER: thing = "an attachment"; break;
                case KIND_LOCATION: thing = "a location"; break;
                case KIND_LIVE_LOCATION: thing = "a live location"; break;
                case KIND_BUMPED: return (who == null ? "Bumped" : who + " bumped") + " a message.";
                default: return null;
            }
            return (who == null ? "Sent " : who + " sent ") + thing + ".";
        }

        /**
         * The text to show for this message: the body, a placeholder for an attachment (followed by its
         * caption, when it has one) or the unsent notice. Never null.
         */
        String display() {
            if (unsent) return UNSENT_TEXT;
            String label = placeholder(wordKind());
            if ((shownHere || place != null || pollText != null || contact != null) && shownLine(kind) != null) label = shownLine(kind);
            if (label == null) return body.isEmpty() && card != null ? card.label() : body;
            return body.isEmpty() ? label : label + "\n" + body;
        }

        /** The kind its words go by. */
        int wordKind() { return gif ? KIND_GIF : kind; }

        /** One picture of this message, to be drawn by itself; {@code kind} as the picture has it. */
        Message piece(long token, int kind, int index) {
            Message piece = new Message(id, threadId, senderId, "", timestampMs, null, Activity.EMPTY, title, encrypted,
                    unread, senderName, hasMessages, kind, false, unsent, null, null, false, null, null);
            piece.whole = this;
            piece.part = token;
            piece.setIndex = index;
            piece.unsaved = unsaved;
            return piece;
        }

        /** Same row with different local state; thread metadata and the sender name are kept. */
        Message with(Preview newPreview, Activity newActivity) {
            Message copy = new Message(id, threadId, senderId, body, timestampMs, newPreview, newActivity,
                    title, encrypted, unread, senderName, hasMessages, wordKind(), edited, unsent, reactions, reply, seen, myReaction,
                    seenBy);
            copy.mentions = mentions;
            copy.poll = poll;
            copy.card = card;
            copy.serverMatch = serverMatch;
            copy.matches = matches;
            copy.unsaved = unsaved;
            copy.chat = chat;
            copy.pinned = pinned;
            copy.place = place;
            copy.pollText = pollText;
            copy.contact = contact;
            copy.earlier = earlier;
            copy.forwarded = forwarded;
            copy.set = set;
            copy.setIndex = setIndex;
            copy.replyLine = replyLine;
            copy.hotEmoji = hotEmoji;
            copy.shownHere = shownHere;
            copy.delivered = delivered;
            copy.marked = marked;
            copy.firstUnread = firstUnread;
            copy.chatPinned = chatPinned;
            copy.chatMuted = chatMuted;
            copy.cardOnly = cardOnly;
            copy.reacted = reacted;
            copy.readers = readers;
            copy.moreReaders = moreReaders;
            return copy;
        }
    }

    /** Immutable newest-first page. Both directional cursors are opaque. */
    static final class Page {
        final List<Message> messages;
        final String nextCursor;
        final String newerCursor;
        final Error error;

        Page(Message[] messages, String nextCursor, int errorCode) {
            this(messages, nextCursor, null, errorCode);
        }

        Page(Message[] messages, String nextCursor, String newerCursor, int errorCode) {
            this.messages = messages == null || messages.length == 0 ? Collections.emptyList()
                    : Collections.unmodifiableList(Arrays.asList(messages.clone()));
            this.nextCursor = nextCursor;
            this.newerCursor = newerCursor;
            this.error = errorFor(errorCode);
        }

        boolean isSuccess() {
            return error == Error.NONE;
        }

        private static Error errorFor(int errorCode) {
            switch (errorCode) {
                case 0:
                    return Error.NONE;
                case 1:
                    return Error.INVALID_REQUEST;
                case 3:
                    return Error.BUSY;
                case 2:
                default:
                    return Error.READ_FAILED;
            }
        }

        static Page failure(Error error) {
            int code = error == Error.INVALID_REQUEST ? 1 : error == Error.BUSY ? 3 : 2;
            return new Page(new Message[0], null, code);
        }
    }

    /** Read latest message heads on the dedicated database worker. */
    static Future<Page> readThreads(String path, String account, String cursor, int limit) {
        if (!validCommon(path, account, cursor, limit)) {
            return completed(Page.failure(Error.INVALID_REQUEST));
        }
        return submit(() -> readThreadsNative(path, account, cursor, limit));
    }

    /**
     * Read conversation metadata (name, encryption, activity) saved by the web session, newest
     * activity first. Each row is a {@link Message} with the thread ID as its ID and a bounded local preview.
     */
    static Future<Page> readThreadMetas(String path, String account, String cursor, int limit) {
        if (!validCommon(path, account, cursor, limit)) {
            return completed(Page.failure(Error.INVALID_REQUEST));
        }
        return submit(() -> readThreadMetasNative(path, account, cursor, limit));
    }

    /**
     * Like {@link #readThreadMetas} for one other list: 1 message requests, 2 spam, 3 archived, 4 unread.
     * The Chats list holds none of them.
     */
    static Future<Page> readThreadList(String path, String account, int list, String cursor, int limit) {
        if (!validCommon(path, account, cursor, limit) || list < 1 || list > 4) {
            return completed(Page.failure(Error.INVALID_REQUEST));
        }
        return submit(() -> readThreadListNative(path, account, list, cursor, limit));
    }

    /** Search all chat headers, participant names and visible saved excerpts in one checked read. */
    static Future<Page> searchChats(String path, String account, String query, String cursor, int limit) {
        if (!validCommon(path, account, cursor, limit) || query == null || query.length() > MAX_QUERY_CHARS
                || !NativeInboxController.hasQueryText(query)) return completed(Page.failure(Error.INVALID_REQUEST));
        return submit(() -> searchChatsNative(path, account, query, cursor, limit));
    }

    /** Read one conversation on the dedicated database worker. */
    static Future<Page> readHistory(
            String path, String account, String threadId, String cursor, int limit) {
        if (!validCommon(path, account, cursor, limit) || !validIdentifier(threadId)) {
            return completed(Page.failure(Error.INVALID_REQUEST));
        }
        return submit(() -> readHistoryNative(path, account, threadId, cursor, limit));
    }

    /** Search stored message bodies. Each continuation requires the exact original query. */
    static Future<Page> searchMessages(
            String path, String account, String query, String cursor, int limit) {
        if (!validCommon(path, account, cursor, limit)
                || query == null || query.isEmpty() || query.length() > MAX_QUERY_CHARS) {
            return completed(Page.failure(Error.INVALID_REQUEST));
        }
        return submit(() -> {
            Page page = searchMessagesNative(path, account, query, cursor, limit);
            if (page == null) return null;
            java.util.Map<String, String> titles = new java.util.HashMap<>();
            for (Message row : page.messages) {
                if (!titles.containsKey(row.threadId))
                    titles.put(row.threadId, chatHeadingNative(path, account, row.threadId));
                row.chat = titles.get(row.threadId);
            }
            return page;
        });
    }

    /** Search one exact conversation without needing to load its history pages. */
    static Future<Page> searchThread(String path, String account, String threadId,
            String query, String cursor, int limit) {
        if (!validCommon(path, account, cursor, limit) || !validIdentifier(threadId)
                || query == null || query.isEmpty() || query.length() > MAX_QUERY_CHARS) {
            return completed(Page.failure(Error.INVALID_REQUEST));
        }
        return submit(() -> searchThreadNative(path, account, threadId, query, cursor, limit));
    }

    /** Start at this exact message. nextCursor reads older rows and newerCursor reads newer rows. */
    static Future<Page> readFromMessage(
            String path, String account, String threadId, String messageId, int limit) {
        if (!validCommon(path, account, null, limit)
                || !validIdentifier(threadId) || !validIdentifier(messageId)) {
            return completed(Page.failure(Error.INVALID_REQUEST));
        }
        return submit(() -> readFromMessageNative(path, account, threadId, messageId, limit));
    }

    /** Read the adjacent newer page. Prepend these rows in their returned order. */
    static Future<Page> readNewerHistory(
            String path, String account, String threadId, String cursor, int limit) {
        if (cursor == null || cursor.isEmpty() || !validCommon(path, account, cursor, limit)
                || !validIdentifier(threadId)) {
            return completed(Page.failure(Error.INVALID_REQUEST));
        }
        return submit(() -> readNewerHistoryNative(path, account, threadId, cursor, limit));
    }

    private static boolean validIdentifier(String value) {
        return value != null && !value.isEmpty() && value.length() <= MAX_IDENTIFIER_CHARS;
    }

    private static boolean validCommon(String path, String account, String cursor, int limit) {
        return path != null
                && path.length() > 0
                && path.length() <= MAX_PATH_CHARS
                && validIdentifier(account)
                && (cursor == null || cursor.length() <= MAX_CURSOR_CHARS)
                && limit >= 1
                && limit <= MAX_PAGE_SIZE;
    }

    // Run only on IO. Return before invoking callbacks so they never hold the lock.
    static <T> T locked(Callable<T> work, T failed, T busy) {
        try {
            DATABASE.lockInterruptibly();
            try {
                T result = work.call();
                return result == null ? failed : result;
            } finally {
                DATABASE.unlock();
            }
        } catch (InterruptedException interrupted) {
            Thread.currentThread().interrupt();
            return busy;
        } catch (Throwable ignored) {
            // JNI/storage details can contain local identifiers or paths.
            return failed;
        }
    }

    static void execute(Runnable operation) { IO.execute(operation); }

    private static final Page FAILED_PAGE = Page.failure(Error.READ_FAILED);
    private static final Page BUSY_PAGE = Page.failure(Error.BUSY);

    private static Future<Page> submit(Callable<Page> work) {
        FutureTask<Page> task = new FutureTask<>(() -> locked(work, FAILED_PAGE, BUSY_PAGE));
        try {
            execute(task);
            return task;
        } catch (RejectedExecutionException ignored) {
            return completed(BUSY_PAGE);
        }
    }

    private static Future<Page> completed(Page page) {
        FutureTask<Page> task = new FutureTask<Page>(() -> page);
        task.run();
        return task;
    }

    /** Saved references only. Each requested favorite is a thread and message ID pair. */
    static native StickerRecents.Entry[] stickerRefsNative(String path, String account, boolean catalogOnly, String[] favorites);

    /** Worker-only title check. Null indicates a failed read. */
    static native String chatHeadingNative(String path, String account, String thread);

    static final class Reaction {
        final String sender, name, emoji;
        Reaction(String sender, String name, String emoji) {
            this.sender = sender;
            this.name = name;
            this.emoji = emoji;
        }
        String who(String owner) {
            return sender.equals(owner) ? "You" : Message.personName(name, sender);
        }
    }

    /**
     * Return 50 people plus one lookahead, all of them or those who chose {@code emoji}. The previous page's
     * last sender is the next boundary.
     */
    static final int REACTION_PAGE = 50;
    static native Reaction[] reactionPeopleNative(String path, String account, String thread, String id, String after,
            String emoji);
    /** The number of people who reacted, then each emoji and its count, most chosen first. */
    static native String[] reactionCountsNative(String path, String account, String thread, String id);
    /** Latest pinned first. A pin whose message is not saved here has an empty sender. */
    static native Message[] pinsNative(String path, String account, String thread);

    /** The time of the edit that replaced it and the text, for each earlier text, oldest first. */
    static native String[] earlierTextsNative(String path, String account, String thread, String id);
    /** Drops every earlier text of the inbox, for logging out. False when that could not be done. */
    static native boolean forgetEarlierNative(String path, String account);
    /** Logging out keeps the saved messages; the texts they had before their edits go. Any worker thread. */
    static boolean forgetEarlier(java.io.File directory, String account) {
        java.io.File inbox = new java.io.File(directory, "web-inbox-" + account + ".sqlite");
        if (!inbox.exists()) return true;
        try { return locked(() -> forgetEarlierNative(inbox.getAbsolutePath(), account), false, false); }
        catch (LinkageError unavailable) { return false; }
    }
    /** The chat of the one saved contact with this username, or null. */
    static native String usernameChatNative(String path, String account, String username);

    private static native Page readThreadsNative(String path, String account, String cursor, int limit);

    private static native Page readThreadMetasNative(String path, String account, String cursor, int limit);
    private static native Page readThreadListNative(String path, String account, int list, String cursor, int limit);
    private static native Page searchChatsNative(String path, String account, String query, String cursor, int limit);

    private static native Page readHistoryNative(
            String path, String account, String threadId, String cursor, int limit);

    private static native Page searchMessagesNative(
            String path, String account, String query, String cursor, int limit);

    private static native Page searchThreadNative(
            String path, String account, String threadId, String query, String cursor, int limit);

    private static native Page readFromMessageNative(
            String path, String account, String threadId, String messageId, int limit);

    private static native Page readNewerHistoryNative(
            String path, String account, String threadId, String cursor, int limit);
}
