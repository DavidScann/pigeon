package org.messengpui.nativeapp;

import java.io.File;
import java.io.FileDescriptor;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.io.RandomAccessFile;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.Set;

/**
 * One verified attachment: its bytes when it is small, an open private file when it is large. A large file's
 * name is deleted as it is taken up, so only this process can reach its content, which goes when the last
 * holder lets go or the process ends. A holder that has let go reads nothing. No Android classes, host-tested.
 */
final class MediaData {
    /** How much of a large file is in memory at once. */
    static final int PIECE = 64 * 1024;
    /** Enough to tell what kind of file it is. */
    private static final int HEAD = 64;

    /** What the holders share. Guarded by itself. */
    private static final class Content {
        byte[] bytes;
        RandomAccessFile file;
        final long length;
        int holders;

        Content(byte[] bytes, RandomAccessFile file, long length) {
            this.bytes = bytes;
            this.file = file;
            this.length = length;
        }

        boolean gone() { return bytes == null && file == null; }

        void drop() {
            if (bytes != null) Arrays.fill(bytes, (byte) 0);
            bytes = null;
            if (file != null) {
                try { file.close(); }
                catch (IOException ignored) { /* The name is already gone. */ }
            }
            file = null;
        }
    }

    /** The large files that are held, for the cap on them and for signing out. */
    private static final Set<Content> FILES = new HashSet<>();

    private final Content content;
    private volatile boolean released;

    private MediaData(Content content) {
        this.content = content;
        synchronized (content) { content.holders++; }
    }

    /** Takes {@code bytes} over: they are wiped with the last holder. Null stays null. */
    static MediaData of(byte[] bytes) {
        return bytes == null ? null : new MediaData(new Content(bytes, null, bytes.length));
    }

    /**
     * Takes up the file a transfer made. Its name is gone when this returns, whatever happens. One that fits
     * the memory limit is read into memory.
     */
    static MediaData adopt(File file) throws IOException { return adopt(file, AttachmentInput.LIMIT); }

    /** As {@link #adopt}, staying a file whatever its size, for one that is handed on by its descriptor. */
    static MediaData take(File file) throws IOException { return adopt(file, 0); }

    private static MediaData adopt(File file, long inMemory) throws IOException {
        RandomAccessFile open = null;
        boolean kept = false;
        try {
            open = new RandomAccessFile(file, "r");
            long length = open.length();
            if (length <= 0) throw new IOException("Empty");
            if (length <= inMemory) {
                byte[] bytes = new byte[(int) length];
                open.readFully(bytes);
                return of(bytes);
            }
            Content content = new Content(null, open, length);
            synchronized (FILES) { FILES.add(content); }
            kept = true;
            return new MediaData(content);
        } finally {
            file.delete();
            if (!kept && open != null) open.close();
        }
    }

    /** The bytes of large files held now. */
    static long held() {
        long total = 0;
        synchronized (FILES) { for (Content content : FILES) total += content.length; }
        return total;
    }

    /** Signing out: every large file goes, whoever holds it. */
    static void revokeAll() {
        ArrayList<Content> all;
        synchronized (FILES) {
            all = new ArrayList<>(FILES);
            FILES.clear();
        }
        for (Content content : all) synchronized (content) { content.drop(); }
    }

    long length() { return content.length; }

    /** The bytes themselves when it is held in memory, else null. */
    byte[] bytes() {
        synchronized (content) { return released ? null : content.bytes; }
    }

    /** A copy of the first bytes, or an empty array when nothing can be read. */
    byte[] head() { return head(HEAD); }

    byte[] head(int most) {
        byte[] head = new byte[(int) Math.min(most, content.length)];
        int read = 0;
        while (read < head.length) {
            int next = readAt(read, head, read, head.length - read);
            if (next < 0) return new byte[0];
            read += next;
        }
        return head;
    }

    /** Like {@code MediaDataSource.readAt}: -1 past the end, and after this holder let go. Any thread. */
    int readAt(long position, byte[] into, int offset, int count) {
        if (count == 0) return 0;
        synchronized (content) {
            if (released || content.gone() || position < 0 || position >= content.length) return -1;
            int wanted = (int) Math.min(count, content.length - position);
            if (content.bytes != null) {
                System.arraycopy(content.bytes, (int) position, into, offset, wanted);
                return wanted;
            }
            try {
                content.file.seek(position);
                return content.file.read(into, offset, wanted);
            } catch (IOException unreadable) { return -1; }
        }
    }

    /** All of it, in pieces. Fails rather than writing less. */
    void writeTo(OutputStream out) throws IOException {
        byte[] piece = new byte[(int) Math.min(PIECE, content.length)];
        try {
            long at = 0;
            while (at < content.length) {
                int read = readAt(at, piece, 0, piece.length);
                if (read <= 0) throw new IOException("Attachment no longer held");
                out.write(piece, 0, read);
                at += read;
            }
        } finally {
            Arrays.fill(piece, (byte) 0);
        }
    }

    /** The open file, or a failure for one held in memory or gone. */
    FileDescriptor descriptor() throws IOException {
        synchronized (content) {
            if (released || content.file == null) throw new IOException("Attachment no longer held");
            return content.file.getFD();
        }
    }

    /** From the start, for a decoder. */
    InputStream stream() {
        return new InputStream() {
            private long at, mark;

            @Override public int read() {
                byte[] one = new byte[1];
                return read(one, 0, 1) == 1 ? one[0] & 255 : -1;
            }

            @Override public int read(byte[] into, int offset, int count) {
                int read = readAt(at, into, offset, count);
                if (read > 0) at += read;
                return read;
            }

            @Override public long skip(long count) {
                long skipped = Math.max(0, Math.min(count, content.length - at));
                at += skipped;
                return skipped;
            }

            @Override public int available() { return (int) Math.min(Integer.MAX_VALUE, content.length - at); }
            @Override public boolean markSupported() { return true; }
            @Override public synchronized void mark(int limit) { mark = at; }
            @Override public synchronized void reset() { at = mark; }
        };
    }

    /** Another holder of the same content, which lets go on its own. Null when it is already gone. */
    MediaData share() {
        synchronized (content) { return released || content.gone() ? null : new MediaData(content); }
    }

    /** The message is gone: the content goes now, whoever else holds it. */
    void revoke() {
        synchronized (content) { content.drop(); }
        synchronized (FILES) { FILES.remove(content); }
    }

    /** Lets go. The last holder wipes the bytes or closes the file. */
    void release() {
        boolean last;
        synchronized (content) {
            if (released) return;
            released = true;
            last = --content.holders == 0;
            if (last) content.drop();
        }
        if (last) synchronized (FILES) { FILES.remove(content); }
    }
}
