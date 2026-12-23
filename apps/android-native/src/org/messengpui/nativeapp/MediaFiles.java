package org.messengpui.nativeapp;

import java.io.File;

/**
 * The one private directory large attachments pass through, outside Android's backup, and how much room
 * there is for one. A file in it has a name only while it is being written or handed over; whatever a killed
 * process left is erased when the next one starts, and everything at sign-out. Host-tested.
 *
 * <p>Implementation choices: at most {@link #LARGEST} for one file, {@link #CAP} for all held at once, and
 * {@link #RESERVE} of the device's free space is left alone.
 */
final class MediaFiles {
    static final String DIRECTORY = "media-files";
    static final long LARGEST = 100L * 1024 * 1024;
    static final long CAP = 3 * LARGEST;
    static final long RESERVE = 64L * 1024 * 1024;

    /** Room promised to transfers that are running. */
    private static long promised;

    final File directory;

    MediaFiles(File directory) { this.directory = directory; }

    /** {@code noBackup} is the app's no-backup directory. */
    static MediaFiles in(File noBackup) { return new MediaFiles(new File(noBackup, DIRECTORY)); }

    /**
     * How long a file may be now. {@code usable} is the free space, {@code taken} what is held or promised.
     * An encrypted one is on disk twice while it is decrypted.
     */
    static long room(long usable, long taken, boolean encrypted) {
        long disk = Math.max(0, usable - RESERVE) / (encrypted ? 2 : 1);
        return Math.max(0, Math.min(LARGEST, Math.min(CAP - taken, disk)));
    }

    /**
     * Sets room aside for one transfer, no more than {@code most}. Give it back with {@link #giveBack}.
     */
    long take(boolean encrypted, long most) {
        synchronized (MediaFiles.class) {
            // A directory that does not exist yet states no free space.
            directory.mkdirs();
            long room = Math.min(most, room(directory.getUsableSpace(), MediaData.held() + promised, encrypted));
            promised += room;
            return room;
        }
    }

    /**
     * Whether another large file of {@code next} bytes can be held with the {@code held} bytes there are and
     * still leave room for the sealed copy of the largest, which is made while it is sent.
     */
    static boolean keeps(long held, long largest, long next) {
        return held + next + Math.max(largest, next) <= CAP;
    }

    static void giveBack(long room) {
        synchronized (MediaFiles.class) { promised -= room; }
    }

    /** Deletes every file. At process start and at sign-out. */
    void sweep() {
        File[] files = directory.listFiles();
        if (files != null) for (File file : files) file.delete();
    }
}
