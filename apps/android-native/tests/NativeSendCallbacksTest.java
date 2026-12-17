package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;

/** Runs against the production send callback, with UI delivery deliberately held/reversed. */
public final class NativeSendCallbacksTest {
    private static final class Editor implements NativeSendCallbacks.Editor {
        String value = "first body";
        int start = 2, end = 6, clears;
        boolean enabled = true, focused = true, composing = true;
        public String text() { return value; }
        public void clear() { value = ""; start = end = 0; composing = false; clears++; }
        public void sendEnabled(boolean enabled) { this.enabled = enabled; }
    }
    private static final class Queue implements NativeSendCallbacks.Submitter {
        final List<String> bodies = new ArrayList<>();
        final List<NativeSendCallbacks.Acknowledgement> callbacks = new ArrayList<>();
        public void submit(String body, NativeSendCallbacks.Acknowledgement callback) {
            bodies.add(body); callbacks.add(callback);
        }
    }
    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }
    private static void rapidDuplicate() {
        Editor editor = new Editor(); Queue queue = new Queue();
        NativeSendCallbacks send = new NativeSendCallbacks(editor, queue);
        check(send.send(), "first Send accepted");
        check(!send.send(), "rapid tap / Enter+tap must not enqueue twice");
        check(queue.bodies.size() == 1 && !editor.enabled, "one transaction and disabled Send");
        queue.callbacks.get(0).complete(false);
        check(!send.send() && editor.value.equals("first body"), "failed queued head retains input and latch");
        queue.callbacks.get(0).complete(true);
        check(editor.enabled && editor.clears == 1 && editor.value.isEmpty(), "accepted same revision clears once");
        queue.callbacks.get(0).complete(true);
        check(editor.clears == 1, "repeated accepted callback is harmless");
    }
    private static void newerEdit(boolean draftAlreadyProcessed) {
        Editor editor = new Editor(); Queue queue = new Queue();
        NativeSendCallbacks send = new NativeSendCallbacks(editor, queue);
        send.send();
        editor.value = draftAlreadyProcessed ? "processed newer draft" : "pending newer draft";
        editor.start = 3; editor.end = 9; send.changed();
        // Draft acknowledgement is deliberately delivered before the older send acknowledgement.
        // Production drafts have no UI success callback: no editor write is permitted here.
        String newer = editor.value;
        queue.callbacks.get(0).complete(true);
        check(editor.value.equals(newer), "newer exact text survives delayed send ack");
        check(editor.start == 3 && editor.end == 9, "newer selection survives");
        check(editor.focused && editor.composing && editor.clears == 0, "same editor focus/composition survives");
        check(editor.enabled && queue.bodies.equals(java.util.Arrays.asList("first body")), "accepted body and release");
        check(send.send(), "newer text can be sent after first transaction accepted");
        queue.callbacks.get(0).complete(true); // Reversed/stale older acknowledgement.
        check(!editor.enabled && editor.value.equals(newer), "old ack cannot release or clear newer send");
        queue.callbacks.get(1).complete(true);
        check(editor.clears == 1, "newer accepted revision clears once");
    }
    private static void detachedEditor() {
        Editor old = new Editor(); Queue queue = new Queue();
        NativeSendCallbacks first = new NativeSendCallbacks(old, queue); first.send(); first.detach();
        Editor live = new Editor(); live.value = "new screen draft";
        NativeSendCallbacks second = new NativeSendCallbacks(live, queue); second.send();
        queue.callbacks.get(1).complete(true); queue.callbacks.get(0).complete(true);
        check(old.value.equals("first body") && old.clears == 0, "detached editor cannot stage a stale clear");
        check(live.clears == 1, "new screen owns its acknowledgement");
    }
    private static void coordinatorDraft(boolean processed) throws Exception {
        Editor editor = new Editor();
        java.util.concurrent.ScheduledExecutorService worker = java.util.concurrent.Executors.newSingleThreadScheduledExecutor();
        List<Runnable> deliveries = java.util.Collections.synchronizedList(new ArrayList<>());
        List<String> sent = new ArrayList<>();
        String[] canonical = {""};
        OrderedCoreCoordinator<String> core = new OrderedCoreCoordinator<>(new OrderedCoreCoordinator.Backend<String>() {
            public String load() { return ""; }
            public OrderedCoreCoordinator.Result<String> dispatch(String snapshot, CoreCommand command) {
                if (command.type.equals("set_draft")) canonical[0] = command.text;
                if (command.type.equals("send_message")) { sent.add(command.text); canonical[0] = ""; }
                return new OrderedCoreCoordinator.Result<>(sent.toString()+canonical[0], canonical[0]);
            }
            public void persist(String snapshot) { }
        }, worker, deliveries::add, 60000);
        try {
            NativeSendCallbacks callbacks = new NativeSendCallbacks(editor, (body, ack) ->
                core.submit(CoreCommand.send(1,body,1), (result, failure) -> ack.complete(failure == null)));
            core.stageDraft(1,editor.value,null);
            check(callbacks.send() && !callbacks.send(), "real queue rejects second transaction");
            worker.submit(() -> {}).get(5,java.util.concurrent.TimeUnit.SECONDS);
            editor.value = processed ? "already persisted new input" : "still queued new input";
            editor.start = 4; editor.end = 13; callbacks.changed();
            core.stageDraft(1,editor.value,null);
            if (processed) {
                core.flush((result,failure)->{});
                worker.submit(() -> {}).get(5,java.util.concurrent.TimeUnit.SECONDS);
                check(core.latest().state.equals(editor.value), "new draft processed before send UI ack");
            } else check(core.stagedDraft(1,core.latest().state).equals(editor.value), "new draft pending before send UI ack");
            List<Runnable> held;
            synchronized (deliveries) { held = new ArrayList<>(deliveries); deliveries.clear(); }
            for (int i=held.size()-1;i>=0;i--) held.get(i).run();
            check(editor.value.equals(processed ? "already persisted new input" : "still queued new input"), "exact editor survives actual coordinator ack");
            check(editor.start == 4 && editor.end == 13 && editor.clears == 0 && editor.focused && editor.composing, "stable editor selection/focus/composition");
            core.flush(null); worker.submit(() -> {}).get(5,java.util.concurrent.TimeUnit.SECONDS);
            check(canonical[0].equals(editor.value) && sent.equals(java.util.Arrays.asList("first body")), "new draft retained and exactly one persistent send");
        } finally { worker.shutdownNow(); }
    }
    public static void main(String[] args) throws Exception {
        if (args.length > 0 && args[0].equals("newer")) { newerEdit(false); return; }
        rapidDuplicate(); newerEdit(false); newerEdit(true); detachedEditor();
        coordinatorDraft(false); coordinatorDraft(true);
        System.out.println("NativeSendCallbacksTest: 6 scenarios passed (including pending/processed real coordinator)");
    }
}
