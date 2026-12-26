package org.messengpui.nativeapp;

import java.util.ArrayDeque;
import java.util.Arrays;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.Consumer;

/**
 * A song or video that is fetched as it is played, a piece at a time, so that it starts before all of it has
 * come and the parts nobody plays are never asked for. No Android classes, host-tested.
 */
final class MediaPieces {
    /** As the native side gives them: about five seconds of a song, and about half a one of a video. */
    static final int PIECE = 32 * 1024, VIDEO = 128 * 1024;
    /** Implementation choice: how much is held. What was used longest ago goes, and is fetched again if needed. */
    private static final int MOST = 16 * 1024 * 1024;
    /** Implementation choices: how many pieces are fetched before they are needed, and how often one is tried. */
    private static final int AHEAD = 3, VIDEO_AHEAD = 12, TRIES = 3;
    private static final long REST_MS = 400;

    interface Source {
        /**
         * The length of the whole in four bytes, the high one first, then the piece. Null when it cannot be had.
         * The length is only read from the first piece, and what the last one has after it is no part of the file.
         */
        byte[] piece(int index);
    }

    private final Source source;
    private final int size, ahead;
    /** More than one, so that a jump does not wait for what is being fetched ahead. */
    private final ExecutorService workers;
    /** All below are guarded by this. */
    private final Map<Integer, byte[]> have = new LinkedHashMap<>(16, 0.75f, true);
    private final ArrayDeque<Integer> line = new ArrayDeque<>();
    private final Set<Integer> fetching = new HashSet<>(), failed = new HashSet<>();
    private int length = -1;
    private boolean closed, broken;

    MediaPieces(Source source) { this(source, PIECE); }

    /** {@code size} is how long {@code source} makes every piece but the last. */
    MediaPieces(Source source, int size) {
        this.source = source;
        this.size = size;
        ahead = size == VIDEO ? VIDEO_AHEAD : AHEAD;
        workers = Executors.newFixedThreadPool(size == VIDEO ? 4 : 2);
    }

    /**
     * A video, whose first piece is fetched here, or null when there is none: it may only be had whole. Blocks.
     */
    static MediaPieces video(Source source) {
        byte[] first = source.piece(0);
        if (first == null || first.length <= 4) return null;
        MediaPieces video = new MediaPieces(source, VIDEO);
        video.came(0, first);
        return video;
    }

    /** Up to {@code most} bytes from the start, of what has been fetched. */
    synchronized byte[] head(int most) {
        byte[] first = have.get(0);
        return first == null ? new byte[0] : Arrays.copyOfRange(first, 4, Math.min(first.length, 4 + most));
    }

    /** Fetches the first piece, which tells the length. {@code done} runs on a worker. */
    void open(Consumer<Boolean> done) {
        // Asked for first, so that this does not wait for a worker that waits for it.
        ahead(0);
        try { workers.execute(() -> done.accept(readAt(0, new byte[1], 0, 1) == 1)); }
        catch (RejectedExecutionException gone) { /* It was closed. */ }
    }

    synchronized int length() { return length; }

    /** Whether something that was needed could not be had. */
    synchronized boolean broken() { return broken; }

    /** Fetches where a moment of the song is, {@code share} of the whole, before it is asked for. */
    void ahead(float share) {
        int length = length();
        want(length < 0 ? 0 : (int) (Math.max(0, Math.min(1, share)) * Math.max(0, length - 1)) / size, false);
    }

    /** Waits for what has not come. Fills {@code into} unless the song ends first; -1 at its end or when it cannot be had. */
    int readAt(long position, byte[] into, int offset, int count) { return readAt(position, into, offset, count, true); }

    /** With {@code heard} false what is played goes before this, and it is no matter when it cannot be had. */
    int readAt(long position, byte[] into, int offset, int count, boolean heard) {
        if (count == 0) return 0;
        int read = 0;
        while (read < count) {
            byte[] piece = position < 0 || length() >= 0 && position >= length() ? null : wait((int) (position / size), heard);
            int within = (int) (position % size) + 4;
            if (piece == null || within >= piece.length) break;
            int part = (int) Math.min(Math.min(count - read, piece.length - within), length() - position);
            System.arraycopy(piece, within, into, offset + read, part);
            read += part;
            position += part;
        }
        return read == 0 ? -1 : read;
    }

    private byte[] wait(int index, boolean heard) {
        synchronized (this) { failed.remove(index); }
        want(index, heard);
        // The first piece is read again and again for the table in it, which says nothing about what comes next.
        for (int next = 1; heard && index > 0 && next <= ahead; next++) want(index + next, false);
        synchronized (this) {
            while (!closed && !have.containsKey(index) && !failed.contains(index)) {
                try { wait(); }
                catch (InterruptedException stopped) { return null; }
            }
            if (failed.contains(index) && !closed && heard) broken = true;
            return closed ? null : have.get(index);
        }
    }

    private synchronized void want(int index, boolean now) {
        if (closed || have.containsKey(index) || fetching.contains(index) || length >= 0 && (long) index * size >= length) return;
        boolean waiting = line.remove(index);
        if (now) line.addFirst(index);
        else line.addLast(index);
        if (waiting) return;
        try { workers.execute(this::next); }
        catch (RejectedExecutionException gone) { /* It was closed. */ }
    }

    private void next() {
        Integer index;
        synchronized (this) {
            index = closed ? null : line.pollFirst();
            if (index == null) return;
            fetching.add(index);
        }
        byte[] piece = null;
        for (int tried = 0; piece == null && tried < TRIES && !closed(); tried++) {
            if (tried > 0) {
                try { Thread.sleep(REST_MS * tried); }
                catch (InterruptedException stopped) { break; }
            }
            try { piece = source.piece(index); }
            catch (RuntimeException | LinkageError | OutOfMemoryError trouble) { /* As if it could not be had. */ }
            if (piece != null && piece.length <= 4) piece = null;
        }
        came(index, piece);
    }

    private void came(Integer index, byte[] piece) {
        synchronized (this) {
            fetching.remove(index);
            if (piece == null) failed.add(index);
            else if (!closed) {
                if (length < 0 && index == 0) length = (piece[0] & 255) << 24 | (piece[1] & 255) << 16 | (piece[2] & 255) << 8 | piece[3] & 255;
                have.put(index, piece);
                Iterator<Integer> oldest = have.keySet().iterator();
                // The one that just came stands last.
                while ((long) have.size() * size > MOST && !oldest.next().equals(index)) oldest.remove();
            }
            notifyAll();
        }
    }

    private synchronized boolean closed() { return closed; }

    /** Whoever waits is let go at once. */
    void close() {
        synchronized (this) {
            closed = true;
            have.clear();
            line.clear();
            notifyAll();
        }
        workers.shutdownNow();
    }
}
