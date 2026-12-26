package org.messengpui.nativeapp;

import java.io.File;
import java.io.IOException;
import java.util.HashSet;
import java.util.Set;

/**
 * One attachment being opened or saved. It can be stopped from any thread, before it starts or while it runs,
 * and says why it gave nothing. No Android classes, host-tested.
 *
 * <p>Implementation choice: one that loads without having been asked for, on a metered network, takes only
 * what fits in memory, and a larger file waits to be asked.
 */
final class MediaTransfer {
    /** The first four are the native side's numbers. */
    static final int CANCELLED = 1, TOO_LARGE = 2, NO_ROOM = 3, FAILED = 4, HELD = 5;

    /** The native transfer, which a host test stands in for. */
    interface Calls {
        /** A number for a new transfer, or 0. */
        long begin();
        /** Bytes done and in all, 0 when unstated; or null. */
        long[] progress(long transfer);
        void cancel(long transfer);
        /** Forgets it and says why it gave nothing, or 0. */
        int end(long transfer);
        /** Blocks. A small verified file as {@code byte[]}, a large one as its private path, or null. */
        Object open(long session, String thread, String message, long token, String directory, long room,
                long transfer);
    }

    private static final Set<MediaTransfer> RUNNING = new HashSet<>();

    /** Takes only what fits in memory. */
    private final boolean smallOnly;
    private Calls calls;
    private long transfer;
    private boolean cancelled;
    private volatile int failure;

    MediaTransfer(boolean smallOnly) { this.smallOnly = smallOnly; }

    synchronized void cancel() {
        cancelled = true;
        if (transfer != 0) calls.cancel(transfer);
    }

    /** Whether it may take a file of any size. */
    boolean whole() { return !smallOnly; }

    synchronized boolean cancelled() { return cancelled; }

    /** Bytes done and in all, or null while nothing runs. */
    synchronized long[] progress() { return transfer == 0 ? null : calls.progress(transfer); }

    /** Why {@link #fetch} gave nothing. */
    int failure() { return failure; }

    /** Signing out: every transfer that runs stops. */
    static void cancelAll() {
        MediaTransfer[] all;
        synchronized (RUNNING) { all = RUNNING.toArray(new MediaTransfer[0]); }
        for (MediaTransfer one : all) one.cancel();
    }

    /** Worker only. The verified file, or null with its {@link #failure}. */
    MediaData fetch(Calls with, MediaFiles files, long session, String thread, String message, long token) {
        // A token of zero is an encrypted attachment.
        long room = files.take(token == 0, smallOnly ? AttachmentInput.LIMIT : MediaFiles.LARGEST);
        synchronized (RUNNING) { RUNNING.add(this); }
        MediaData data = null;
        int why = FAILED;
        try {
            synchronized (this) {
                if (cancelled) {
                    failure = CANCELLED;
                    return null;
                }
                calls = with;
                transfer = with.begin();
                if (transfer == 0) {
                    failure = FAILED;
                    return null;
                }
            }
            Object got = null;
            try {
                got = with.open(session, thread, message, token, files.directory.getAbsolutePath(), room,
                        transfer);
            } finally {
                synchronized (this) {
                    why = with.end(transfer);
                    transfer = 0;
                }
            }
            if (got instanceof byte[]) data = MediaData.of((byte[]) got);
            else if (got instanceof String) data = MediaData.adopt(new File((String) got));
        } catch (IOException unreadable) {
            why = FAILED;
        } finally {
            MediaFiles.giveBack(room);
            synchronized (RUNNING) { RUNNING.remove(this); }
        }
        if (cancelled()) {
            if (data != null) data.release();
            failure = CANCELLED;
            return null;
        }
        if (data == null) {
            failure = why == 0 ? FAILED : why;
            // Whether it was the limit or the disk is told when it is asked for.
            if (smallOnly && failure == NO_ROOM) failure = HELD;
        }
        return data;
    }
}
