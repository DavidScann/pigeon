package org.messengpui.nativeapp;

import java.util.concurrent.Executor;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;

/**
 * The media viewer's one full file. Asking for another, or closing, releases what is held before anything
 * else is fetched, and a result for an entry that is no longer shown is released where it lands. No Android
 * classes, host-tested.
 *
 * <p>{@code worker} must run one job at a time. {@link #show}, {@link #release} and {@link #close} belong to
 * the {@code main} thread.
 */
final class MediaLoad<R extends MediaLoad.Resource> {
    /** A fetched file with whatever was made from it. */
    interface Resource { void release(); }

    /** Runs on the worker. {@code wanted} turns false once the result would be dropped. Null means it failed. */
    interface Job<R> { R run(BooleanSupplier wanted); }

    private final Executor worker, main;
    private volatile long ticket;
    private boolean closed;
    /** Made by the worker and not yet handed over. Guarded by this. */
    private R pending;
    private R held;

    MediaLoad(Executor worker, Executor main) {
        this.worker = worker;
        this.main = main;
    }

    /** {@code done} gets the result on the main thread, null for a failure, unless another call came first. */
    void show(Job<R> job, Consumer<R> done) {
        if (closed) return;
        release();
        long mine = ticket;
        try {
            worker.execute(() -> run(mine, job, done));
        } catch (RejectedExecutionException closing) {
            done.accept(null);
        }
    }

    private void run(long mine, Job<R> job, Consumer<R> done) {
        if (mine != ticket) return;
        R made = null;
        try {
            made = job.run(() -> mine == ticket);
        } catch (RuntimeException | LinkageError | OutOfMemoryError failed) {
            // Told as a failure.
        }
        synchronized (this) {
            if (mine != ticket) {
                if (made != null) made.release();
                return;
            }
            pending = made;
        }
        main.execute(() -> deliver(mine, done));
    }

    private void deliver(long mine, Consumer<R> done) {
        R value;
        synchronized (this) {
            if (mine != ticket) return;
            value = pending;
            pending = null;
        }
        held = value;
        done.accept(value);
    }

    R held() { return held; }

    /** Drops whatever is still on its way, and keeps what is held. */
    void cancel() {
        synchronized (this) {
            ++ticket;
            if (pending != null) pending.release();
            pending = null;
        }
    }

    void release() {
        synchronized (this) {
            ++ticket;
            if (pending != null) pending.release();
            pending = null;
        }
        if (held != null) {
            R old = held;
            held = null;
            old.release();
        }
    }

    void close() {
        closed = true;
        release();
    }
}
