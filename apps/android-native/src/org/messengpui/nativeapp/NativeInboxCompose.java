package org.messengpui.nativeapp;

import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.Executor;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.Consumer;

/** Local text only. No queued item has been submitted to a remote service. */
final class NativeInboxCompose {
    enum Error { NONE, INVALID, STORAGE, CONFLICT, FULL, BUSY }
    static final int LIMIT = 50;
    // Private JNI projection. Only a binding with an exact, known revision can request it.
    private static final int SAVE_REUSE_PENDING = 4;

    static final class Reply {
        /** {@code sender} is the original sender's ID; {@code name} is what they are called here, or null. */
        final String id, sender, excerpt, name;

        Reply(String id, String sender, String excerpt) { this(id, sender, excerpt, null); }

        Reply(String id, String sender, String excerpt, String name) {
            this.id = id;
            this.sender = sender;
            this.excerpt = excerpt;
            this.name = name;
        }

        static Reply from(NativeInbox.Message message) {
            return new Reply(message.id, message.senderId, excerpt(message.display()), message.senderName);
        }

        static String id(Reply reply) { return reply == null ? null : reply.id; }
    }

    // Match the Rust excerpt without scanning or retaining the full text.
    private static String excerpt(String text) {
        int end = 0;
        for (int i = 0; i < 160 && end < text.length(); i++) {
            end += Character.charCount(text.codePointAt(end));
        }
        return end < text.length() ? text.substring(0, end) + "…" : text;
    }

    static final class Pending {
        final String clientId, body;
        final long timestampMs;
        final Reply reply;

        Pending(String clientId, String body, long timestampMs) {
            this(clientId, body, timestampMs, null);
        }

        Pending(String clientId, String body, long timestampMs, Reply reply) {
            this.clientId = clientId;
            this.body = body;
            this.timestampMs = timestampMs;
            this.reply = reply;
        }
    }

    static final class Snapshot {
        final long revision;
        final String draft;
        final Reply reply;
        final List<Pending> pending;
        final Error error;

        Snapshot(long revision, String draft, Pending[] items, int code) {
            this(revision, draft, null, items, code);
        }

        Snapshot(long revision, String draft, Reply reply, Pending[] items, int code) {
            error = code == 0 ? Error.NONE : code == 1 ? Error.INVALID : code == 3 ? Error.CONFLICT
                    : code == 4 ? Error.FULL : code == 5 ? Error.BUSY : Error.STORAGE;
            this.revision = revision;
            this.draft = draft;
            this.reply = reply;
            pending = items.length == 0 ? Collections.emptyList()
                    : Collections.unmodifiableList(Arrays.asList(items.clone()));
        }

        private Snapshot(long revision, String draft, Reply reply, List<Pending> pending) {
            this.revision = revision;
            this.draft = draft;
            this.reply = reply;
            this.pending = pending;
            error = Error.NONE;
        }

        // Successful revision-checked draft writes cannot touch pending messages.
        // Retain the immutable list so a save needs no ListView rebind.
        Snapshot afterSave(Snapshot result) {
            return pending == result.pending ? result
                    : new Snapshot(result.revision, result.draft, result.reply, pending);
        }

        NativeInbox.Preview preview() {
            if (revision == 0 || error != Error.NONE) return null;
            boolean hasDraft = !draft.isEmpty() || reply != null;
            String text = hasDraft || pending.isEmpty() ? draft : pending.get(pending.size() - 1).body;
            return new NativeInbox.Preview(revision, hasDraft, pending.size(), excerpt(text));
        }

        boolean samePending(Snapshot other) {
            if (pending.size() != other.pending.size()) return false;
            for (int i = 0; i < pending.size(); i++) {
                Pending left = pending.get(i), right = other.pending.get(i);
                if (!left.clientId.equals(right.clientId) || left.timestampMs != right.timestampMs
                        || !left.body.equals(right.body)
                        || !java.util.Objects.equals(Reply.id(left.reply), Reply.id(right.reply))) return false;
            }
            return true;
        }
    }

    static final Snapshot FAILED = new Snapshot(0, "", new Pending[0], 2);
    static final Snapshot BUSY = new Snapshot(0, "", new Pending[0], 5);

    static final class Command {
        static final int LOAD = 0, SAVE = 1, QUEUE = 2, REMOVE = 3;
        final int operation;
        final long revision, timestampMs;
        final String clientId, text, replyId;

        private Command(int operation, long revision, String id, String text, long timestamp, String replyId) {
            this.operation = operation;
            this.revision = revision;
            clientId = id;
            this.text = text;
            timestampMs = timestamp;
            this.replyId = replyId;
        }

        static Command load() { return new Command(LOAD, 0, null, null, 0, null); }
        static Command save(long revision, String draft) {
            return save(revision, draft, null);
        }
        static Command save(long revision, String draft, String replyId) {
            return new Command(SAVE, revision, null, draft, 0, replyId);
        }
        static Command queue(long revision, String id, String text, long timestamp) {
            return queue(revision, id, text, timestamp, null);
        }
        static Command queue(long revision, String id, String text, long timestamp, String replyId) {
            return new Command(QUEUE, revision, id, text, timestamp, replyId);
        }
        static Command remove(long revision, String id) {
            return new Command(REMOVE, revision, id, null, 0, null);
        }
    }

    interface Store {
        void apply(Command command, Consumer<Snapshot> callback);
    }

    /** Share one bounded FIFO with the received-message reader, including across Activities.
     * Accepted commands survive detaching the editor. Callbacks run after releasing SQLite. */
    static Store bind(String path, String owner, String thread, Executor ui) {
        return new Store() {
            // One immutable result per live binding, accessed only on the serial worker.
            // SQLite still checks the owner, history, queue contents and revision on every save.
            private Snapshot previous;

            private Snapshot execute(Command command) {
                boolean reuse = command.operation == Command.SAVE && previous != null
                        && command.revision == previous.revision && !previous.pending.isEmpty();
                Snapshot result = applyNative(path, owner, thread,
                        reuse ? SAVE_REUSE_PENDING : command.operation, command.revision,
                        command.clientId, command.text, command.timestampMs, command.replyId);
                return reuse && result != null && result.error == Error.NONE ? previous.afterSave(result) : result;
            }

            @Override public void apply(Command command, Consumer<Snapshot> callback) {
                try {
                    NativeInbox.execute(() -> {
                        Snapshot result = NativeInbox.locked(() -> execute(command), FAILED, BUSY);
                        previous = result.error == Error.NONE ? result : null;
                        try {
                            ui.execute(() -> callback.accept(result));
                        } catch (RejectedExecutionException stopped) {
                            // The process UI has shut down. A new owner will read durable state.
                        }
                    });
                } catch (RejectedExecutionException full) {
                    // Nothing ran. Tell the caller immediately even if the app queue is full.
                    callback.accept(BUSY);
                }
            }
        };
    }

    private static native Snapshot applyNative(String path, String owner, String thread, int operation,
            long revision, String id, String text, long timestampMs, String replyId);

    private NativeInboxCompose() {}
}
