package org.messengpui.nativeapp;

import java.util.concurrent.Executor;
import java.util.concurrent.Future;
import java.util.regex.Pattern;

/** The signed-in inbox reads local snapshots. Only its separate sender can transmit text. */
final class NativeWebInbox {
    static final String READ_ONLY_NOTICE = "Read-only · sending is not available here";
    static final String EMPTY = "No messages saved on this device";
    private static final Pattern SPACING = Pattern.compile("[\\s\\p{Z}]+");

    private NativeWebInbox() {}

    /** The saved name, or the conversation ID when the server sent none. */
    static String title(NativeInbox.Message thread) {
        String name = thread.title == null ? "" : thread.title.trim();
        return name.isEmpty() ? thread.threadId : name;
    }

    /** Only the saved message can supply preview text. Never infer content from metadata. */
    /** For one person, and for any chat in the list. */
    static final String TYPING = "Typing…";

    /** What the open chat says while being typed to. Names are those of {@link NativeWebSession#typingNative}. */
    static String typing(String[] names) {
        if (names.length == 0) return TYPING;
        String first = names[0].trim(), second = names.length > 1 ? names[1].trim() : "";
        if (names.length == 1) return (first.isEmpty() ? "Someone" : first) + " is typing…";
        if (names.length > 2 || first.isEmpty() || second.isEmpty()) return names.length + " people are typing…";
        return first + " and " + second + " are typing…";
    }

    /** Above this the list stops counting (implementation choice; Messenger was seen to state 83). */
    private static final int MOST_NEW = 99;

    static String preview(NativeInbox.Message row, boolean mine) {
        if (!row.hasMessages) return EMPTY;
        if (row.unread > 1 && !mine) return row.unread > MOST_NEW ? MOST_NEW + "+ new messages" : row.unread + " new messages";
        if (row.reacted != null) {
            String who = row.reacted[1].trim();
            String words = NativeInbox.Message.reactedWords(row.reacted[0], Integer.parseInt(row.reacted[2]));
            return who.isEmpty() || who.equals(title(row)) ? words : who + " r" + words.substring(1);
        }
        if (row.unsent) return row.unsentNotice(mine);
        String text = SPACING.matcher(row.display()).replaceAll(" ").trim();
        if (text.isEmpty()) return "Message";
        String name = row.senderName == null ? "" : row.senderName.trim();
        boolean titled = name.isEmpty() || name.equals(title(row));
        String sent = row.cardOnly || row.body.trim().isEmpty()
                ? NativeInbox.Message.sentLine(row.cardOnly ? NativeInbox.KIND_OTHER : row.wordKind(), mine ? "You" : titled ? null : name) : null;
        // There is no "Sent a file." in the reference, so a named chat keeps the name.
        if (sent != null && !mine && titled && row.kind == NativeInbox.KIND_DOCUMENT)
            sent = name.isEmpty() ? null : NativeInbox.Message.sentLine(row.kind, name);
        if (sent != null) return sent + (row.edited ? " · Edited" : "");
        String prefix = mine ? "You: " : titled ? "" : name + ": ";
        return prefix + text + (row.edited ? " · Edited" : "");
    }

    static final class Reader implements NativeInboxController.Reader {
        private final NativeSendFlow.Sender sender;

        Reader() { this(null); }

        /** @param sender how to send into a supported chat, or null for a purely read-only inbox */
        Reader(NativeSendFlow.Sender sender) { this.sender = sender; }

        @Override public boolean readOnly() { return true; }

        @Override public NativeSendFlow.Sender sender() { return sender; }

        @Override public NativeInboxCompose.Store compose(String path, String account, String threadId,
                Executor mainExecutor) { return null; }

        @Override public NativeInboxActivity.Store activity(String path, String account, Executor mainExecutor) {
            return null;
        }

        @Override public Future<NativeInbox.Page> readThreads(String path, String account, String cursor, int limit) {
            return NativeInbox.readThreadMetas(path, account, cursor, limit);
        }

        @Override public Future<NativeInbox.Page> readList(String path, String account,
                NativeInboxController.ThreadList list, String cursor, int limit) {
            return NativeInbox.readThreadList(path, account, list.code, cursor, limit);
        }

        @Override public boolean searchesChats() { return true; }

        @Override public Future<NativeInbox.Page> searchChats(String path, String account, String filter, String cursor, int limit) {
            return NativeInbox.searchChats(path, account, filter, cursor, limit);
        }

        @Override public Future<NativeInbox.Page> readHistory(
                String path, String account, String threadId, String cursor, int limit) {
            return NativeInbox.readHistory(path, account, threadId, cursor, limit);
        }

        @Override public Future<NativeInbox.Page> readNewerHistory(
                String path, String account, String threadId, String cursor, int limit) {
            return NativeInbox.readNewerHistory(path, account, threadId, cursor, limit);
        }

        @Override public Future<NativeInbox.Page> searchMessages(
                String path, String account, String query, String cursor, int limit) {
            return NativeInbox.searchMessages(path, account, query, cursor, limit);
        }

        @Override public Future<NativeInbox.Page> searchThread(
                String path, String account, String thread, String query, String cursor, int limit) {
            return NativeInbox.searchThread(path, account, thread, query, cursor, limit);
        }

        @Override public Future<NativeInbox.Page> readFromMessage(
                String path, String account, String threadId, String messageId, int limit) {
            return NativeInbox.readFromMessage(path, account, threadId, messageId, limit);
        }
    }
}
