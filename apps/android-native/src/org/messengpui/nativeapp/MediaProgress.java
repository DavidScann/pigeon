package org.messengpui.nativeapp;

/** What is said while a large attachment arrives, or when none does. No Android classes, host-tested. */
final class MediaProgress {
    private MediaProgress() {}

    /** Why a transfer the person asked for gave nothing. */
    static String refusal(int why) {
        return why == MediaTransfer.NO_ROOM ? "Not enough free space to open this attachment"
                : why == MediaTransfer.TOO_LARGE ? "This attachment is over 100 MB"
                : why == MediaTransfer.CANCELLED ? "Cancelled" : "Attachment unavailable or expired";
    }

    private static long megabytes(long bytes) { return (bytes + 500_000) / 1_000_000; }

    /**
     * The line for {@code progress}, done and in all, or null for one that shows none: not running, or not
     * over the size that is held in memory.
     */
    static String line(long[] progress) {
        if (progress == null) return null;
        long done = progress[0], total = progress[1];
        if (total > AttachmentInput.LIMIT) return megabytes(done) + " MB of " + megabytes(total) + " MB";
        if (total == 0 && done > AttachmentInput.LIMIT) return megabytes(done) + " MB";
        return null;
    }
}
