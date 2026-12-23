package org.messengpui.nativeapp;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.io.RandomAccessFile;
import java.nio.channels.FileChannel;
import java.util.Arrays;

/**
 * A picked file too large to hold in memory, copied to a private file, cleaned there and held from it until
 * the session has its own hold on it. No Android classes, host-tested.
 *
 * <p>Implementation choices: the limits, and that pictures stay within the memory limit, because taking their
 * location out rebuilds them in memory. A video is changed where it is.
 */
final class LargeAttachment {
    /** Unencrypted chats, the figure the mautrix-meta bridge states. */
    static final long PLAIN = 25L * 1000 * 1000;
    /** Encrypted chats, Meta's public figure for its app. */
    static final long ENCRYPTED = 100L * 1000 * 1000;

    static final class TooLarge extends IOException {}
    static final class NoRoom extends IOException {}
    static final class Cancelled extends IOException {}

    /** How far a copy is, and the way to give it up. The copy looks between pieces; any thread may cancel. */
    static final class Watch {
        private volatile long done, total;
        private volatile boolean cancelled;
        /** How far a video conversion is, 0 to 100, or -1 while nothing is converted. */
        volatile int percent = -1;

        void cancel() { cancelled = true; }
        boolean cancelled() { return cancelled; }

        /** Bytes copied and, when the provider states it, in all, else 0. */
        long[] progress() { return new long[] {done, total}; }
    }

    final MediaData data;
    /** Whether {@link MediaCleaner} left nothing to warn about. */
    final boolean clean;

    private LargeAttachment(MediaData data, boolean clean) {
        this.data = data;
        this.clean = clean;
    }

    static long limit(boolean encrypted) { return encrypted ? ENCRYPTED : PLAIN; }

    /** Whether a file of this type is sent from disk when it is too large for memory. */
    static boolean takes(String mime) { return mime != null && !mime.startsWith("image/"); }

    /**
     * Worker only. Copies {@code in} whole, within the route's limit and the room there is, or fails.
     * {@code expected} is the size the provider states, or -1.
     */
    static LargeAttachment copy(InputStream in, long expected, MediaFiles files, boolean encrypted)
            throws IOException {
        // An encrypted one is on disk twice while it is sealed.
        return copy(in, expected, files, limit(encrypted), encrypted, null);
    }

    /**
     * The same within {@code limit}. {@code sealed} leaves room for the copy that sealing makes, and
     * {@code watch}, when given, hears how far it is and can stop it.
     */
    static LargeAttachment copy(InputStream in, long expected, MediaFiles files, long limit, boolean sealed,
            Watch watch) throws IOException {
        if (expected > limit) throw new TooLarge();
        long room = files.take(sealed, limit);
        File file = null;
        try {
            if (expected > room || room <= 0) throw new NoRoom();
            file = File.createTempFile("send", "", files.directory);
            long total = 0;
            if (watch != null) watch.total = Math.max(0, expected);
            byte[] piece = new byte[MediaData.PIECE];
            try (OutputStream out = new FileOutputStream(file)) {
                while (true) {
                    if (watch != null && watch.cancelled) throw new Cancelled();
                    int read = in.read(piece);
                    if (read < 0) break;
                    total += read;
                    if (total > limit) throw new TooLarge();
                    if (total > room) throw new NoRoom();
                    out.write(piece, 0, read);
                    if (watch != null) watch.done = total;
                }
            } finally {
                Arrays.fill(piece, (byte) 0);
            }
            if (total == 0) throw new IOException("Empty attachment");
            boolean clean = clean(file);
            if (watch != null && watch.cancelled) throw new Cancelled();
            return new LargeAttachment(MediaData.take(file), clean);
        } finally {
            MediaFiles.giveBack(room);
            if (file != null) file.delete();
        }
    }

    private static boolean clean(File file) throws IOException {
        try (RandomAccessFile open = new RandomAccessFile(file, "rw")) {
            Boolean whole = MediaCleaner.cleanMovie(
                    open.getChannel().map(FileChannel.MapMode.READ_WRITE, 0, open.length()));
            return whole != null && whole;
        }
    }
}
