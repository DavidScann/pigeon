package org.messengpui.nativeapp;

import java.util.concurrent.Executor;
import java.util.concurrent.Future;

/** The signed-in inbox reads local snapshots. Only its separate sender can transmit text. */
final class NativeWebInbox {
    static final String READ_ONLY_NOTICE = "Read-only";
    static final String EMPTY = "No messages yet";

    private NativeWebInbox() {}

    /** The saved name, or the conversation ID when the server sent none. */
    static String title(NativeInbox.Message thread) {
        String name = thread.title == null ? "" : thread.title.trim();
        return name.isEmpty() ? thread.threadId : name;
    }

    /** For one person, and for any chat in the list. */
    static final String TYPING = "Typing…";

    /** What the open chat says while being typed to. Names are those of {@link NativeWebSession#typingNative}. */
    static String typing(String[] names) {
        return NativeWords.typingNative(names);
    }

    /** The line under a chat's name. Only the saved message can supply it; never infer content from metadata. */
    static String preview(NativeInbox.Message row, boolean mine) {
        if (!row.hasMessages) return EMPTY;
        int flags = (mine ? NativeWords.OURS : 0) | (row.here() ? NativeWords.HERE : 0) | (row.cardOnly ? NativeWords.CARD_ONLY : 0)
                | (row.edited ? NativeWords.EDITED : 0) | (row.unsent ? NativeWords.UNSENT : 0);
        String[] news = row.reacted;
        return NativeWords.previewNative(title(row), row.senderName, row.wordKind(), row.body, row.card == null ? null : row.card.label(),
                flags, row.unread, news == null ? null : news[0], news == null ? null : news[1], news == null ? 0 : Integer.parseInt(news[2]));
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
