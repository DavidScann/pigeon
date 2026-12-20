package org.messengpui.nativeapp;

import java.util.concurrent.Executor;
import java.util.concurrent.Future;

/**
 * Read-only source for the Facebook web session's inbox database. Thread rows come from the
 * saved conversation metadata, history and search from the saved plain messages. It has no
 * composition store and no local activity store, so nothing can be written or sent through it.
 */
final class NativeWebInbox {
    static final String ENCRYPTED_NOTICE = "End-to-end encrypted conversations can't be read in this version yet.";
    static final String READ_ONLY_NOTICE = "Read-only · sending is not available here";

    private NativeWebInbox() {}

    /** An encrypted thread opens like a plain one once messages from the encrypted client are saved. */
    static boolean readable(NativeInbox.Message thread) { return !thread.encrypted || thread.hasMessages; }

    /** The saved name, or the conversation ID when the server sent none. */
    static String title(NativeInbox.Message thread) {
        String name = thread.title == null ? "" : thread.title.trim();
        return name.isEmpty() ? thread.threadId : name;
    }

    /**
     * One line under the title. It only describes the thread (encryption, unread count, last
     * activity). It never stands in for message content.
     *
     * @param when a formatted last-activity time, or null when unknown
     */
    static String subtitle(NativeInbox.Message thread, String when) {
        StringBuilder text = new StringBuilder(!thread.encrypted ? "Open to read saved messages"
                : readable(thread) ? "End-to-end encrypted" : "Encrypted · not readable yet");
        if (thread.unread > 0) text.append(" · ").append(thread.unread).append(" unread");
        if (when != null && !when.isEmpty()) text.append(" · ").append(when);
        return text.toString();
    }

    static final class Reader implements NativeInboxController.Reader {
        private final NativeSendFlow.Sender sender;

        Reader() { this(null); }

        /** @param sender how to send into an encrypted one-to-one chat, or null for a purely read-only inbox */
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
