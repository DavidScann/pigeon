package org.messengpui.nativeapp;

import java.util.concurrent.Executor;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.Consumer;

/** Device-local reaction and read choices for opaque received message IDs. */
final class NativeInboxActivity {
    static final int MARK_READ = 7, MARK_UNREAD = 8;
    static final int OK = 0, INVALID = 1, FAILED = 2, CONFLICT = 3, STALE = 4, BUSY = 5;
    private static final Result FAILURE = new Result(FAILED, null);
    private static final Result REJECTED = new Result(BUSY, null);
    private static final String[] SYMBOLS = {"", "❤️", "👍", "😂", "😮", "😢", "😡"};
    private static final String[] LABELS = {"", "Love", "Like", "Laugh", "Wow", "Sad", "Angry"};

    static String symbol(int code) { return SYMBOLS[code]; }
    static String label(int code) { return LABELS[code]; }

    static final class Result {
        final int status;
        final NativeInbox.Activity current;

        Result(int status, NativeInbox.Activity current) {
            this.status = status;
            this.current = current;
        }
    }

    interface Store {
        void apply(NativeInbox.Message row, int choice, Consumer<Result> completion);
    }

    /** Activity recreation can occur between the accepted write and its callback.
     * Main-loop only. Hold the result while there is no attached controller. */
    static final class Write {
        final NativeInbox.Message row;
        final int choice;
        final Store store;
        private Consumer<Write> observer;
        private Result result;

        Write(NativeInbox.Message row, int choice, Store store) {
            this.row = row;
            this.choice = choice;
            this.store = store;
        }

        void start() {
            store.apply(row, choice, reply -> {
                if (result != null) return;
                result = reply == null ? FAILURE : reply;
                if (observer != null) observer.accept(this);
            });
        }

        void observe(Consumer<Write> next) { observer = next; }
        void detach(Consumer<Write> current) { if (observer == current) observer = null; }
        Result result() { return result; }
    }

    static boolean marker(int choice) { return choice == MARK_READ || choice == MARK_UNREAD; }

    static Store bind(String path, String owner, Executor ui) {
        return (row, choice, completion) -> {
            long expected = marker(choice) ? row.activity.readRevision : row.activity.reactionRevision;
            try {
                NativeInbox.execute(() -> {
                    Result result = NativeInbox.locked(() -> changeNative(path, owner, row.threadId, row.id,
                            expected, choice), FAILURE, REJECTED);
                    try {
                        ui.execute(() -> completion.accept(result));
                    } catch (RejectedExecutionException stopped) {
                        // A new process reads committed activity with its next received page.
                    }
                });
            } catch (RejectedExecutionException full) {
                completion.accept(REJECTED);
            }
        };
    }

    private static native Result changeNative(String path, String owner, String thread, String message,
            long expected, int choice);

    private NativeInboxActivity() {}
}
