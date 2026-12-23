package org.messengpui.nativeapp;

import java.util.HashSet;
import java.util.Set;
import java.util.concurrent.Executor;
import java.util.concurrent.RejectedExecutionException;

/**
 * Runs something once a saved message is unsent, deleted or expired: what was taken out of it, such as a copy
 * handed to another app, has to go too. It outlives the screen that made it, until it is stopped or has run.
 * No Android classes, host-tested.
 */
final class MessageGone {
    /** Whether the message is still there. Asked on the worker. */
    interface Look { boolean there(); }

    /** The list of listeners holds weakly, so this keeps a watch until it ends. */
    private static final Set<MessageGone> WATCHING = new HashSet<>();

    private NativeInbox.Changes changes;
    private Runnable changed;
    private volatile boolean over;

    private MessageGone() {}

    /**
     * Looks now, and again after every change to the saved chats of {@code account}. {@code gone} runs once, on
     * {@code main}.
     */
    static MessageGone watch(String inbox, String account, Look look, Executor worker, Executor main,
            Runnable gone) {
        MessageGone watch = new MessageGone();
        Runnable check = () -> {
            if (watch.over) return;
            boolean there = true;
            try { there = look.there(); }
            catch (RuntimeException | LinkageError unreadable) { /* The next change asks. */ }
            if (there) return;
            main.execute(() -> {
                if (watch.over) return;
                watch.stop();
                gone.run();
            });
        };
        watch.changed = () -> {
            try { worker.execute(check); }
            catch (RejectedExecutionException closing) { /* The process is ending. */ }
        };
        synchronized (WATCHING) { WATCHING.add(watch); }
        watch.changes = NativeInbox.Changes.observe(inbox, account, watch.changed);
        watch.changed.run();
        return watch;
    }

    void stop() {
        over = true;
        changes.remove(changed);
        synchronized (WATCHING) { WATCHING.remove(this); }
    }

    /** How many watches are running. */
    static int running() {
        synchronized (WATCHING) { return WATCHING.size(); }
    }
}
