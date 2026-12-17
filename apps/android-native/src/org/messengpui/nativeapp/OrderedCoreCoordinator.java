package org.messengpui.nativeapp;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;
import java.util.Deque;
import java.util.Iterator;
import java.util.concurrent.Executor;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;

/** Ordered native I/O. Only pending consecutive edits coalesce; commands are barriers. */
public final class OrderedCoreCoordinator<S> {
    public interface Backend<S> {
        String load() throws Exception;
        Result<S> dispatch(String snapshot, CoreCommand command) throws Exception;
        void persist(String snapshot) throws Exception;
        default void reset() throws Exception {}
        default void close() throws Exception {}
    }
    /** A save may already be durable. Retrying the command could duplicate it. */
    public static final class ReloadRequired extends Exception {
        public ReloadRequired(String message){super(message);}
        public ReloadRequired(String message,Throwable cause){super(message,cause);}
    }
    public interface Completion<S> { void complete(Result<S> result, Throwable failure); }
    public static final class Result<S> {
        public final String snapshot;
        public final S state;
        public Result(String snapshot, S state) { this.snapshot = snapshot; this.state = state; }
    }
    private final class Job {
        CoreCommand command;
        Completion<S> completion;
        long readyAt;
        boolean running;
        Job(CoreCommand command, Completion<S> completion, long readyAt) {
            this.command = command; this.completion = completion; this.readyAt = readyAt;
        }
    }
    private final Backend<S> backend;
    private final ScheduledExecutorService worker;
    private final Executor delivery;
    private final long debounceNanos;
    private final Deque<Job> jobs = new ArrayDeque<>();
    private ScheduledFuture<?> wake;
    private String snapshot;
    private Result<S> latest;
    private Throwable blocked;
    private long dispatches;
    private long persists;
    private long failureGeneration;
    private final java.util.Map<Long,String> recoveryDrafts = new java.util.LinkedHashMap<>();
    /** Explicit cancellation is distinct from a failed transaction waiting for Retry. */
    public static final class CommandCancelled extends Exception {
        private CommandCancelled() { super("Pending action canceled; history and draft text retained"); }
    }

    public OrderedCoreCoordinator(Backend<S> backend, ScheduledExecutorService worker, Executor delivery, long debounceMs) {
        this.backend = backend; this.worker = worker; this.delivery = delivery;
        this.debounceNanos = TimeUnit.MILLISECONDS.toNanos(debounceMs);
    }
    public void stageDraft(long thread, String text, Completion<S> onFailure) {
        stage(CoreCommand.draft(thread, text), onFailure);
    }
    public void stageSearch(String query, Completion<S> completion) {
        stage(CoreCommand.search(query), completion);
    }
    private synchronized void stage(CoreCommand command, Completion<S> completion) {
        if (command.type.equals("set_draft")) recoveryDrafts.remove(command.thread);
        Job tail = jobs.peekLast();
        long ready = System.nanoTime() + debounceNanos;
        if (tail != null && !tail.running && tail.command.coalescesWith(command)) {
            tail.command = command; tail.completion = completion; tail.readyAt = ready;
        } else jobs.addLast(new Job(command, completion, ready));
        schedule();
        if (blocked != null) deliver(completion, blocked);
    }
    /** All preceding draft/search jobs run before this command, even during the debounce interval. */
    public synchronized void submit(CoreCommand command, Completion<S> completion) {
        for (java.util.Map.Entry<Long,String> draft : recoveryDrafts.entrySet())
            jobs.addLast(new Job(CoreCommand.draft(draft.getKey(),draft.getValue()),null,0));
        recoveryDrafts.clear();
        for (Job job : jobs) job.readyAt = 0;
        jobs.addLast(new Job(command, completion, 0));
        schedule();
        if (blocked != null) deliver(completion, blocked);
    }
    public void flush(Completion<S> completion) { submit(CoreCommand.barrier(), completion); }
    public synchronized void retry() {
        if(blocked instanceof ReloadRequired)return;
        failureGeneration++; blocked = null; for (Job job : jobs) job.readyAt = 0; schedule();
    }
    /** Explicit reload drops uncertain actions, retaining their text for an explicit resend. */
    public synchronized void reload(Completion<S> completion) {
        if(!(blocked instanceof ReloadRequired))throw new IllegalStateException("Reload requires a stopped uncertain save");
        List<Completion<S>> canceled=new ArrayList<>();
        for(Job job:jobs){
            if(job.command.type.equals("set_draft") || job.command.type.equals("send_message"))
                recoveryDrafts.put(job.command.thread,job.command.text);
            if(job.completion!=null)canceled.add(job.completion);
        }
        failureGeneration++;jobs.clear();blocked=null;
        if(wake!=null)wake.cancel(false);
        for(Completion<S> callback:canceled)deliver(callback,new CommandCancelled());
        jobs.add(new Job(CoreCommand.reload(),completion,0));schedule();
    }
    /** Explicit owner teardown runs after queued work on the same worker. */
    public void close(Completion<S> completion) {submit(CoreCommand.release(),completion);}
    /** Cancel rejected work only after an explicit choice. Never runs queued sends. */
    public synchronized boolean correctRejected() {
        if (!(blocked instanceof CoreActionRejected)) return false;
        List<Completion<S>> canceled = new ArrayList<>();
        for (Job job : jobs) {
            CoreCommand command=job.command;
            if (command.type.equals("set_draft")) recoveryDrafts.put(command.thread,command.text);
            else if (command.type.equals("send_message") && !recoveryDrafts.containsKey(command.thread))
                recoveryDrafts.put(command.thread,command.text);
            if (job.completion!=null) canceled.add(job.completion);
        }
        failureGeneration++;
        jobs.clear();
        blocked=null;
        if(wake!=null)wake.cancel(false);
        // Keep drafts visible but do not retry invalid input until another edit or boundary.
        for(Completion<S> completion : canceled)deliver(completion,new CommandCancelled());
        return true;
    }
    /** Explicit destructive recovery only; never called by lifecycle or executor shutdown. */
    public synchronized void reset(Completion<S> completion) {
        failureGeneration++;
        recoveryDrafts.clear();
        jobs.addLast(new Job(CoreCommand.reset(), completion, 0));
        // A failed head must be discarded only after an explicit reset choice.
        if (blocked != null) {
            Job reset = jobs.peekLast(); jobs.clear(); jobs.add(reset); blocked = null;
        }
        for (Job job : jobs) job.readyAt = 0;
        schedule();
    }
    public synchronized String stagedDraft(long thread, String fallback) {
        Iterator<Job> iterator = jobs.descendingIterator();
        while (iterator.hasNext()) {
            CoreCommand command = iterator.next().command;
            if (command.thread == thread && command.type.equals("set_draft")) return command.text;
            if (command.thread == thread && command.type.equals("send_message")) break;
        }
        return recoveryDrafts.containsKey(thread) ? recoveryDrafts.get(thread) : fallback;
    }
    public synchronized Result<S> latest() { return latest; }
    public synchronized Throwable failure() { return blocked; }
    public synchronized long[] counts() { return new long[]{dispatches, persists}; }
    private synchronized void schedule() {
        if (blocked != null || jobs.isEmpty() || jobs.peekFirst().running) return;
        if (wake != null) wake.cancel(false);
        long delay = Math.max(0, jobs.peekFirst().readyAt - System.nanoTime());
        wake = worker.schedule(this::drain, delay, TimeUnit.NANOSECONDS);
    }
    private void drain() {
        while (true) {
            Job job;
            synchronized (this) {
                if (blocked != null || jobs.isEmpty()) return;
                job = jobs.peekFirst();
                if (job.readyAt > System.nanoTime()) { schedule(); return; }
                job.running = true;
            }
            try {
                if(job.command.type.equals("reload")){snapshot=backend.load();}
                if (snapshot == null) snapshot = backend.load();
                Result<S> next;
                if(job.command.type.equals("release")){backend.close();next=latest;}
                else if (job.command.type.equals("barrier")) next = latest;
                else {
                    String input = job.command.type.equals("reset") ? "" : snapshot;
                    synchronized (this) { dispatches++; }
                    if(job.command.type.equals("reset"))backend.reset();
                    next = backend.dispatch(input, job.command.type.equals("reset") || job.command.type.equals("reload") ? CoreCommand.init() : job.command);
                    if (!next.snapshot.equals(snapshot)) {
                        backend.persist(next.snapshot);
                        synchronized (this) { persists++; }
                    }
                    // Publish canonical state only after persistence succeeds. Failed jobs stay at the head.
                    snapshot = next.snapshot;
                }
                synchronized (this) {
                    if (next != null) latest = next;
                    jobs.removeFirst();
                }
                if (!job.command.type.equals("set_draft")) deliver(job.completion, null);
            } catch (Exception | LinkageError failure) {
                List<Completion<S>> waiting=new ArrayList<>();
                synchronized (this) {
                    job.running = false; blocked = failure;
                    for(Job pending : jobs)if(pending.completion!=null)waiting.add(pending.completion);
                }
                // Dependent screens/actions must learn why their barrier cannot finish.
                for(Completion<S> completion : waiting)deliver(completion, failure);
                return;
            }
        }
    }
    private void deliver(Completion<S> completion, Throwable failure) {
        if (completion == null) return;
        final long generation;
        synchronized(this){generation=failureGeneration;}
        delivery.execute(() -> {
            Result<S> current;
            synchronized (OrderedCoreCoordinator.this) {
                if(failure!=null && !(failure instanceof CommandCancelled)
                        && (generation!=failureGeneration || blocked!=failure))return;
                current = latest;
            }
            completion.complete(current, failure);
        });
    }
}
