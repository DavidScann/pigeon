package org.messengpui.nativeapp;

import java.util.ArrayDeque;
import java.util.function.Consumer;
import org.messengpui.nativeapp.NativeInboxCompose.Command;
import org.messengpui.nativeapp.NativeInboxCompose.Error;
import org.messengpui.nativeapp.NativeInboxCompose.Pending;
import org.messengpui.nativeapp.NativeInboxCompose.Reply;
import org.messengpui.nativeapp.NativeInboxCompose.Snapshot;

/** No clock or device required. Control every asynchronous completion explicitly. */
public final class NativeInboxEditorTest {
    static int assertions;
    static void check(boolean condition, String reason) {
        assertions++;
        if (!condition) throw new AssertionError(reason);
    }

    private static final class Job {
        final Command command;
        final Consumer<Snapshot> callback;
        Job(Command c, Consumer<Snapshot> cb) { command = c; callback = cb; }
    }

    private final ArrayDeque<Job> work = new ArrayDeque<>();
    private final NativeInboxEditor editor = new NativeInboxEditor((command, callback) -> {
        check(work.isEmpty(), "at most one operation in flight");
        work.add(new Job(command, callback));
    });
    private int renders;
    private final Runnable observer = () -> renders++;

    private NativeInboxEditorTest() { editor.attach(observer); }

    private Job take(int operation, long revision) {
        Job job = work.remove();
        check(job.command.operation == operation && job.command.revision == revision,
                "exact operation and revision");
        return job;
    }

    private static Snapshot success(long revision, String draft, Pending... items) {
        return new Snapshot(revision, draft, items, 0);
    }

    private static Pending pending(Command command) {
        return new Pending(command.clientId, command.text, command.timestampMs);
    }

    private void load(long revision, String draft, Pending... items) {
        take(Command.LOAD, 0).callback.accept(success(revision, draft, items));
    }

    private void ordered() {
        check(!editor.loaded() && editor.canLeave(), "read in progress does not block back");
        editor.edit("premature");
        editor.queue();
        load(7, "draft");
        check(editor.text().equals("draft") && editor.canQueue(), "restores draft");
        editor.edit("changed");
        editor.flush();
        Job save = take(Command.SAVE, 7);
        for (int i = 0; i < 1000; i++) editor.edit("fast " + i);
        editor.flush();
        editor.queue();
        editor.queue();
        editor.edit("later 🐡");
        editor.select(7, 1);
        check(work.isEmpty() && editor.busy() && !editor.canLeave(), "bounded while saving");
        save.callback.accept(success(8, "changed"));
        Job queue = take(Command.QUEUE, 8);
        check(queue.command.text.equals("fast 999") && !editor.canQueue(), "queue barrier");
        save.callback.accept(success(0, "obsolete"));
        check(editor.text().equals("later 🐡") && editor.selectionStart() == 7
                && editor.selectionEnd() == 1, "selection and newer draft survive");
        editor.detach(observer);
        int old = renders;
        Pending item = pending(queue.command);
        queue.callback.accept(success(9, "", item));
        Job last = take(Command.SAVE, 9);
        check(last.command.text.equals("later 🐡") && old == renders, "flush even while detached");
        editor.attach(observer);
        last.callback.accept(success(10, last.command.text, item));
        check(editor.canLeave() && editor.canQueue() && editor.pending().size() == 1, "saved");
        editor.queue();
        Job next = take(Command.QUEUE, 10);
        check(!next.command.clientId.equals(item.clientId), "new queue identity");
        next.callback.accept(success(11, "", item, pending(next.command)));
        check(editor.text().isEmpty() && !editor.canQueue() && editor.canLeave(), "cleared after commit");
        editor.remove(item);
        editor.remove(item);
        Job remove = take(Command.REMOVE, 11);
        check(remove.command.clientId.equals(item.clientId), "remove by identity");
        editor.edit("retain");
        remove.callback.accept(success(12, "", pending(next.command)));
        editor.remove(item);
        check(work.isEmpty() && editor.text().equals("retain"), "stale remove and pending inputs");
    }

    private void retry() {
        take(Command.LOAD, 0).callback.accept(NativeInboxCompose.BUSY);
        check(!editor.loaded() && editor.error() == Error.BUSY, "busy load");
        editor.retry();
        load(0, "");
        editor.edit("one");
        editor.queue();
        Job failed = take(Command.QUEUE, 0);
        failed.callback.accept(NativeInboxCompose.FAILED);
        check(editor.needsCheck() && !editor.canQueue(), "must reconcile unknown queue");
        take(Command.LOAD, 0).callback.accept(NativeInboxCompose.FAILED);
        editor.useSaved();
        check(!editor.canLeave() && editor.text().equals("one"), "cannot discard unknown result");
        editor.retry();
        load(0, "");
        check(work.isEmpty() && editor.error() == Error.STORAGE, "avoid automatic replay");
        editor.retry();
        Job retried = take(Command.QUEUE, 0);
        check(retried.command.clientId.equals(failed.command.clientId)
                && retried.command.timestampMs == failed.command.timestampMs, "retry reuses payload and key");
        retried.callback.accept(NativeInboxCompose.FAILED);
        Pending item = pending(retried.command);
        load(1, "", item);
        check(editor.text().isEmpty() && editor.pending().size() == 1
                && editor.canLeave(), "committed but response lost");
        editor.remove(item);
        take(Command.REMOVE, 1).callback.accept(NativeInboxCompose.FAILED);
        load(1, "", item);
        check(editor.removing() && editor.error() == Error.STORAGE, "failed removal");
        editor.retry();
        take(Command.REMOVE, 1).callback.accept(NativeInboxCompose.FAILED);
        load(2, "");
        check(editor.pending().isEmpty() && editor.canLeave(), "confirmed removal");
        editor.edit("data");
        editor.flush();
        take(Command.SAVE, 2).callback.accept(NativeInboxCompose.FAILED);
        load(3, "data");
        check(editor.error() == Error.NONE && editor.canLeave(), "confirmed save");
    }

    private void conflicts() {
        load(1, "first");
        editor.edit("mine");
        editor.flush();
        editor.queue();
        take(Command.SAVE, 1).callback.accept(new Snapshot(0, "", new Pending[0], 3));
        load(2, "other");
        editor.retry();
        editor.flush();
        check(editor.error() == Error.CONFLICT && !editor.canQueue() && work.isEmpty(), "explicit choice");
        editor.keepMine();
        Job chosen = take(Command.SAVE, 2);
        check(chosen.command.text.equals("mine"), "keep current text using fresh revision");
        chosen.callback.accept(success(3, "mine"));
        check(work.isEmpty() && editor.canQueue(), "conflict cancels dependent queue request");
        editor.queue();
        Job queued = take(Command.QUEUE, 3);
        editor.edit("newer");
        editor.flush();
        queued.callback.accept(NativeInboxCompose.FAILED);
        load(5, "another draft", pending(queued.command));
        check(editor.text().equals("newer") && work.isEmpty() && editor.error() == Error.CONFLICT,
                "intervening draft never overwritten after ambiguous queue");
        editor.useSaved();
        check(editor.text().equals("another draft") && editor.canLeave(), "use disk without writing");
        editor.queue();
        take(Command.QUEUE, 5).callback.accept(NativeInboxCompose.BUSY);
        editor.edit("after refusal");
        editor.flush();
        take(Command.SAVE, 5).callback.accept(success(6, "after refusal"));
        check(work.isEmpty() && !editor.queueing(), "do not retry after user edit");
        editor.queue();
        Job raced = take(Command.QUEUE, 6);
        editor.edit("even newer");
        editor.flush();
        raced.callback.accept(success(8, "intervening", pending(raced.command)));
        check(work.isEmpty() && editor.text().equals("even newer") && editor.error() == Error.CONFLICT,
                "a replay with newer revision cannot overwrite the intervening draft");
    }

    private void staleSave(int refusal, boolean delayed, Pending... after) {
        load(1, "same");
        editor.edit("");
        editor.flush();
        editor.edit("same");
        editor.queue();
        take(Command.SAVE, 1).callback.accept(new Snapshot(0, "", new Pending[0], refusal));
        if (delayed) {
            take(Command.LOAD, 0).callback.accept(NativeInboxCompose.BUSY);
            check(editor.needsCheck(), "failed read retains save disposition");
            editor.retry();
        }
        load(2, "", after);
        check(editor.error() == Error.CONFLICT && work.isEmpty() && !editor.queueing(),
                "a competing clear or queue cannot acknowledge this save");
        check(editor.text().equals("same") && editor.pending().size() == after.length,
                "conflicting text remains editable alongside current pending items");
        editor.keepMine();
        take(Command.SAVE, 2).callback.accept(success(3, "same", after));
        check(work.isEmpty() && editor.canQueue(), "keeping the draft requires a fresh queue tap");
    }

    private void lostSave(Pending reloaded, boolean changed) {
        Pending before = new Pending("id", "body", 1);
        load(2, "old", before);
        editor.edit("next");
        editor.flush();
        editor.queue();
        take(Command.SAVE, 2).callback.accept(NativeInboxCompose.FAILED);
        load(3, "next", reloaded);
        if (changed) {
            check(editor.error() == Error.CONFLICT && work.isEmpty(), "pending payload changed");
        } else {
            check(editor.pending().get(0) == before, "unchanged pending item retains identity");
            Job queued = take(Command.QUEUE, 3);
            queued.callback.accept(success(4, "", reloaded, pending(queued.command)));
            check(editor.canLeave(), "verified lost save permits one dependent queue");
        }
    }

    private static final Reply ONE = new Reply("1", "Mai", "same");
    private static final Reply TWO = new Reply("01", "Mai", "same");

    private static Snapshot quoted(long revision, String text, Reply reply, Pending... items) {
        return new Snapshot(revision, text, reply, items, 0);
    }

    private void replyChanges() {
        check(!editor.canReply(), "no replies before restore");
        take(Command.LOAD, 0).callback.accept(quoted(2, "here", ONE));
        editor.select(3, 1);
        editor.replyTo(new Reply("1", "Mai", "same"));
        check(work.isEmpty() && editor.canLeave() && editor.reply() == ONE, "same target is a no-op");
        editor.replyTo(TWO);
        Job first = take(Command.SAVE, 2);
        check("01".equals(first.command.replyId) && first.command.text.equals("here")
                && editor.dirty() && editor.selectionStart() == 3 && editor.selectionEnd() == 1,
                "target changes preserve text selection");
        editor.replyTo(null);
        check(work.isEmpty() && editor.reply() == null, "clear while saving");
        first.callback.accept(quoted(3, "here", TWO));
        Job clear = take(Command.SAVE, 3);
        check(clear.command.replyId == null && clear.command.text.equals("here"), "clear quote, keep text");
        clear.callback.accept(success(4, "here"));
        check(editor.canLeave() && editor.reply() == null, "cleared edit saved");
        editor.edit("");
        editor.replyTo(ONE);
        editor.requestExit(NativeInboxEditor.Destination.FIND);
        editor.replyTo(TWO);
        check(!editor.canReply() && editor.reply() == ONE && !editor.canQueue(), "quote only while leaving");
        take(Command.SAVE, 4).callback.accept(quoted(5, "", ONE));
        check(editor.canLeave() && editor.savedPreview().draft, "quote-only draft committed");
    }

    private void replyQueue() {
        load(0, "");
        editor.edit("answer");
        editor.replyTo(ONE);
        Job first = take(Command.SAVE, 0);
        editor.replyTo(TWO);
        editor.queue();
        editor.edit("new");
        editor.flush();
        check(editor.reply() == null && !editor.canReply(), "editing ahead of queue starts unquoted");
        first.callback.accept(quoted(1, "answer", ONE));
        Job queue = take(Command.QUEUE, 1);
        check("01".equals(queue.command.replyId) && queue.command.text.equals("answer"),
                "queue captures exact target even behind a save");
        Pending item = new Pending(queue.command.clientId, "answer", queue.command.timestampMs, TWO);
        queue.callback.accept(success(2, "", item));
        Job newer = take(Command.SAVE, 2);
        check(newer.command.replyId == null && newer.command.text.equals("new"), "do not inherit a consumed target");
        newer.callback.accept(success(3, "new"));
        check(editor.canLeave() && editor.pending().get(0) == item, "queue and draft retained separately");
    }

    private void lostQuote(boolean queue, boolean same) {
        take(Command.LOAD, 0).callback.accept(quoted(3, "answer", ONE));
        if (queue) editor.queue();
        else editor.replyTo(TWO);
        Job change = take(queue ? Command.QUEUE : Command.SAVE, 3);
        change.callback.accept(NativeInboxCompose.FAILED);
        check(!editor.canReply() && !editor.canLeave(), "resolve lost write first");
        if (queue) {
            load(4, "", new Pending(change.command.clientId, "answer", change.command.timestampMs, same ? ONE : TWO));
        } else take(Command.LOAD, 0).callback.accept(quoted(4, "answer", same ? TWO : ONE));
        if (same) {
            check(editor.canLeave() && editor.error() == Error.NONE && editor.reply() == (queue ? null : TWO),
                    "exact recovered quote accepted");
        } else {
            check(editor.error() == Error.CONFLICT && editor.reply() == (queue ? ONE : TWO)
                    && !editor.canLeave(), "different quote cannot acknowledge lost write");
            editor.useSaved();
            check(editor.canLeave() && editor.reply() == (queue ? null : ONE), "use saved restores target");
        }
    }

    private void bounds() {
        Pending[] full = new Pending[50];
        for (int i = 0; i < full.length; i++) full[i] = new Pending("key" + i, "msg", i);
        load(50, "draft", full);
        check(!editor.canQueue() && editor.canRemove(), "full queue permits removal");
        editor.edit("\ud800");
        editor.flush();
        check(!editor.valid() && work.isEmpty() && !editor.canLeave(), "incomplete surrogate kept in editor");
        editor.useSaved();
        check(editor.canLeave() && editor.text().equals("draft"), "return to last valid draft");
        editor.remove(full[0]);
        take(Command.REMOVE, 50).callback.accept(success(51, "draft"));
        editor.edit("\u2002\u0085\r\n");
        check(!editor.canQueue() && editor.valid(), "whitespace draft only");
        String limit = new String(new char[16384]).replace("\0", "🧵");
        check(NativeInboxEditor.validText(limit) && !NativeInboxEditor.validText(limit + "a"), "byte bound");
        String chars = new String(new char[20000]);
        check(NativeInboxEditor.validText(chars) && !NativeInboxEditor.validText(chars + "a"), "scalar bound");
    }

    public static void main(String[] args) {
        new NativeInboxEditorTest().ordered();
        new NativeInboxEditorTest().retry();
        new NativeInboxEditorTest().conflicts();
        Pending other = new Pending("other", "same", 77);
        new NativeInboxEditorTest().staleSave(3, false, other);
        new NativeInboxEditorTest().staleSave(3, true);
        new NativeInboxEditorTest().staleSave(2, true, other);
        new NativeInboxEditorTest().lostSave(new Pending("id", "body", 1), false);
        new NativeInboxEditorTest().lostSave(new Pending("id", "changed", 1), true);
        new NativeInboxEditorTest().lostSave(new Pending("id", "body", 2), true);
        new NativeInboxEditorTest().lostSave(new Pending("other", "body", 1), true);
        new NativeInboxEditorTest().lostSave(new Pending("id", "body", 1, ONE), true);
        new NativeInboxEditorTest().replyChanges();
        new NativeInboxEditorTest().replyQueue();
        for (boolean queue : new boolean[]{true, false}) {
            new NativeInboxEditorTest().lostQuote(queue, false);
            new NativeInboxEditorTest().lostQuote(queue, true);
        }
        new NativeInboxEditorTest().bounds();
        System.out.println("NativeInboxEditorTest: " + assertions + " assertions passed");
    }
}
