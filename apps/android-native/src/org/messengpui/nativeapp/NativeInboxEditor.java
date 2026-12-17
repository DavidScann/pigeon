package org.messengpui.nativeapp;

import java.util.Collections;
import java.util.List;
import java.util.Objects;
import java.util.UUID;

import org.messengpui.nativeapp.NativeInboxCompose.Command;
import org.messengpui.nativeapp.NativeInboxCompose.Error;
import org.messengpui.nativeapp.NativeInboxCompose.Pending;
import org.messengpui.nativeapp.NativeInboxCompose.Reply;
import org.messengpui.nativeapp.NativeInboxCompose.Snapshot;
import org.messengpui.nativeapp.NativeInboxCompose.Store;

/** Main-loop state of one local conversation. A detached editor never owns a View.
 * At most one command and one user action wait on storage. Edits coalesce into text. */
final class NativeInboxEditor {
    private final Store store;
    private Runnable listener;
    private Snapshot saved;
    private Command active, uncertain, retryRemoval;
    private boolean rejected;
    private Pending queue;
    private Reply reply;
    private Reply requestedReply;
    private long edit, queuedEdit;
    private String text = "";
    private Error error = Error.NONE;
    private boolean flushRequested, valid = true;
    enum Destination { BACK, FIND }
    private Destination destination;
    private int start, end;

    NativeInboxEditor(Store store) { this(store, null); }

    NativeInboxEditor(Store store, Reply requestedReply) {
        this.store = store;
        this.requestedReply = requestedReply;
    }

    // Only a live composer may accept this intent, after restoring the local
    // text. A detached load completing after Back must never save a new quote.
    Reply takeRequestedReply() {
        if (listener == null || !canReply()) return null;
        Reply target = requestedReply;
        requestedReply = null;
        return target;
    }

    void attach(Runnable observer) {
        listener = observer;
        if (saved == null && active == null && error == Error.NONE) submit(Command.load());
        else render();
    }

    void detach(Runnable observer) {
        if (listener != observer) return;
        listener = null;
        flush();
    }

    private void render() { if (listener != null) listener.run(); }

    String text() { return text; }
    int selectionStart() { return start; }
    int selectionEnd() { return end; }
    boolean loaded() { return saved != null; }
    boolean valid() { return valid; }
    boolean busy() { return active != null; }
    Reply reply() { return reply; }
    boolean dirty() {
        return loaded() && (!saved.draft.equals(text) || !Objects.equals(Reply.id(saved.reply), Reply.id(reply)));
    }
    boolean canLeave() { return !loaded() || (!busy() && !dirty() && uncertain == null && queue == null); }
    boolean leaving() { return destination != null; }
    Destination destination() { return destination; }

    void requestExit(Destination next) {
        // Retain the exact navigation intent across rotation. A later Back may
        // supersede Find, but a delayed Find must never supersede Back.
        if (!leaving() || next == Destination.BACK) {
            destination = valid && error == Error.NONE ? next : null;
        }
        flush();
    }
    Error error() { return error; }
    boolean needsCheck() { return uncertain != null; }
    boolean queueing() { return queue != null; }
    boolean removing() { return retryRemoval != null; }
    List<Pending> pending() { return saved == null ? Collections.emptyList() : saved.pending; }
    NativeInbox.Preview savedPreview() { return saved == null ? null : saved.preview(); }

    void select(int from, int to) {
        if (from < 0 || to < 0 || from > text.length() || to > text.length()) return;
        start = from;
        end = to;
    }

    private void replace(String next) {
        text = next;
        start = end = next.length();
        valid = validText(next);
        edit++;
    }

    private void restoreDraft(Snapshot snapshot) {
        reply = snapshot.reply;
        replace(snapshot.draft);
    }

    boolean canReply() {
        return loaded() && !leaving() && queue == null && uncertain == null && error == Error.NONE
                && (active == null || active.operation == Command.SAVE);
    }

    boolean ownsReply(Reply target) {
        if (target == null || !canReply()) return false;
        if (reply == target) return true;
        for (Pending item : pending()) if (item.reply == target) return true;
        return false;
    }

    void replyTo(Reply next) {
        if (!canReply() || Objects.equals(Reply.id(reply), Reply.id(next))) return;
        reply = next;
        edit++;
        // A change of target is a draft edit even before any text is typed.
        flush();
    }

    // Count Unicode scalars and bytes without allocating a second copy of the input.
    static boolean validText(String value) {
        if (value.length() > 40000) return false;
        int scalars = 0, bytes = 0;
        for (int i = 0; i < value.length();) {
            int point = value.codePointAt(i);
            if (point >= 0xd800 && point <= 0xdfff) return false;
            i += Character.charCount(point);
            bytes += point < 128 ? 1 : point < 2048 ? 2 : point < 65536 ? 3 : 4;
            if (++scalars > 20000 || bytes > 65536) return false;
        }
        return true;
    }

    void edit(String next) {
        if (!loaded() || next.equals(text)) return;
        destination = null;
        // Text typed while Queue is in flight starts a separate draft. The
        // immutable queued payload keeps the original target for retries.
        if (queue != null && queuedEdit == edit && busy()) reply = null;
        replace(next);
        if (uncertain == null && error != Error.CONFLICT) {
            error = Error.NONE;
            // An explicitly rejected action never follows an edit as a new queue request.
            if (!busy()) {
                queue = null;
                retryRemoval = null;
            }
        }
        render();
    }

    void flush() {
        flushRequested = true;
        advance();
    }

    boolean canQueue() {
        return loaded() && queue == null && uncertain == null && error == Error.NONE && valid
                && (active == null || active.operation == Command.SAVE)
                && pending().size() < NativeInboxCompose.LIMIT && NativeInboxController.hasQueryText(text);
    }

    void queue() {
        if (!canQueue()) return;
        queue = new Pending(UUID.randomUUID().toString(), text, System.currentTimeMillis(), reply);
        queuedEdit = edit;
        advance();
    }

    boolean canRemove() {
        return loaded() && !busy() && queue == null && uncertain == null && error == Error.NONE;
    }

    void remove(Pending item) {
        if (canRemove() && pending().contains(item)) {
            submit(Command.remove(saved.revision, item.clientId));
        }
    }

    // A retry of a failed write checks disk first. Conflicts require the user to choose
    // whose draft to keep. A failed Queue is never silently resubmitted after a conflict.
    void retry() {
        if (busy() || error == Error.NONE || error == Error.CONFLICT) return;
        error = Error.NONE;
        if (uncertain != null || !loaded()) submit(Command.load());
        else if (retryRemoval != null) {
            Command retry = retryRemoval;
            retryRemoval = null;
            submit(retry);
        } else flush();
    }

    void useSaved() {
        if (busy() || !loaded() || uncertain != null) return;
        queue = null;
        retryRemoval = null;
        flushRequested = false;
        error = Error.NONE;
        restoreDraft(saved);
        render();
    }

    void keepMine() {
        if (busy() || error != Error.CONFLICT || uncertain != null || !valid) return;
        error = Error.NONE;
        flush();
    }

    private void advance() {
        if (busy() || !loaded() || error != Error.NONE || uncertain != null) {
            render();
            return;
        }
        if (queue != null) {
            submit(Command.queue(saved.revision, queue.clientId, queue.body, queue.timestampMs, Reply.id(queue.reply)));
        } else if (flushRequested && dirty() && valid) {
            flushRequested = false;
            submit(Command.save(saved.revision, text, Reply.id(reply)));
        } else {
            flushRequested = false;
            render();
        }
    }

    private void submit(Command command) {
        active = command;
        render();
        store.apply(command, result -> {
            if (active != command) return;
            active = null;
            if (result.error != Error.NONE) {
                if (command.operation != Command.LOAD && (result.error == Error.STORAGE
                        || result.error == Error.CONFLICT || result.error == Error.FULL)) {
                    uncertain = command;
                    // A refusal is definitive even if the subsequent read has to be retried.
                    // Another editor may have cleared exactly the same draft by queueing it.
                    rejected = result.error != Error.STORAGE;
                    if (rejected) queue = null;
                    submit(Command.load());
                    return;
                }
                if (command.operation == Command.REMOVE) retryRemoval = command;
                destination = null;
                error = result.error;
                render();
                return;
            }
            if (uncertain != null) {
                commandChecked(result);
                return;
            }
            // An idempotent retry may return a newer draft written after this queue request.
            if (command.operation == Command.QUEUE && result.revision != command.revision + 1) {
                uncertain = command;
                commandChecked(result);
            } else accept(command, result);
        });
    }

    private void commandChecked(Snapshot disk) {
        Command prior = uncertain;
        uncertain = null;
        boolean refused = rejected;
        rejected = false;
        boolean found = false;
        for (Pending item : disk.pending) {
            if (item.clientId.equals(prior.clientId) && (prior.operation == Command.REMOVE
                    || (item.body.equals(prior.text) && item.timestampMs == prior.timestampMs
                    && Objects.equals(Reply.id(item.reply), prior.replyId)))) {
                found = true;
            }
        }
        boolean committed = prior.operation == Command.QUEUE && found
                || prior.operation == Command.REMOVE && !found
                || prior.operation == Command.SAVE && disk.draft.equals(prior.text)
                && Objects.equals(Reply.id(disk.reply), prior.replyId) && saved.samePending(disk);
        if (!refused && committed && disk.revision == prior.revision + 1) {
            accept(prior, disk);
            return;
        }
        // Same revision means no change. Keep the original queue key for an explicit retry.
        saved = disk;
        destination = null;
        if (refused || disk.revision != prior.revision) {
            if (!refused && prior.operation == Command.QUEUE && found && queuedEdit == edit) restoreDraft(disk);
            queue = null;
            error = Error.CONFLICT;
        } else {
            if (prior.operation == Command.REMOVE) retryRemoval = prior;
            error = Error.STORAGE;
        }
        render();
    }

    private void accept(Command command, Snapshot result) {
        saved = command.operation == Command.SAVE ? saved.afterSave(result) : result;
        if (command.operation == Command.LOAD) {
            restoreDraft(saved);
        } else if (command.operation == Command.QUEUE) {
            if (edit == queuedEdit) restoreDraft(saved);
            queue = null;
        }
        advance();
    }
}
