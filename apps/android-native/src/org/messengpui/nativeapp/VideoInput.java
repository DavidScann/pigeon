package org.messengpui.nativeapp;

import android.content.ContentResolver;
import android.content.res.AssetFileDescriptor;
import android.media.MediaDataSource;
import android.net.Uri;
import android.system.ErrnoException;
import android.system.Os;
import android.system.OsConstants;
import java.io.Closeable;
import java.io.FileDescriptor;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;

/**
 * A video that is to be read for converting: the provider's own open file, which is read where it is, or a private
 * file that is held. Every reader is given its own view and reads by position, so that they share nothing.
 *
 * <p>Only a provider that hands over something that cannot be read by position, such as a pipe, is copied first,
 * within what {@link MediaFiles} allows one file.
 */
final class VideoInput implements Closeable {
    static final String UNSEEKABLE = "This app can hand over videos of up to 100 MB only. Save the video to the "
            + "phone and send it from there";

    private final AssetFileDescriptor file;
    private final long offset, length;
    private final MediaData held;
    private boolean closed;

    private VideoInput(AssetFileDescriptor file, long offset, long length, MediaData held) {
        this.file = file;
        this.offset = offset;
        this.length = length;
        this.held = held;
    }

    /** Takes its own hold on {@code data}. */
    static VideoInput of(MediaData data) throws IOException {
        MediaData mine = data.share();
        if (mine == null) throw new IOException("Attachment no longer held");
        return new VideoInput(null, 0, mine.length(), mine);
    }

    /**
     * Worker only. Opens what a provider offers when it can be read where it lies, which is quick; else null.
     */
    static VideoInput inPlace(ContentResolver resolver, Uri uri) throws IOException {
        AssetFileDescriptor file = resolver.openAssetFileDescriptor(uri, "r");
        if (file == null) return null;
        boolean kept = false;
        try {
            long size = seekable(file);
            if (size < 0 || size > VideoRules.SOURCE_BYTES) return null;
            kept = true;
            return new VideoInput(file, file.getStartOffset(), size, null);
        } finally {
            if (!kept) file.close();
        }
    }

    /**
     * Worker only. Opens what a provider offers; the open file stays readable after the permission to open it has
     * gone.
     *
     * @param stated the size the provider states, or -1
     */
    static VideoInput open(ContentResolver resolver, Uri uri, long stated, MediaFiles files,
            LargeAttachment.Watch watch) throws IOException {
        AssetFileDescriptor file = resolver.openAssetFileDescriptor(uri, "r");
        if (file == null) throw new IOException("Not opened");
        boolean kept = false;
        try {
            long size = seekable(file);
            if (size >= 0) {
                if (size > VideoRules.SOURCE_BYTES) throw new VideoRules.Refused(VideoRules.HUGE);
                kept = true;
                return new VideoInput(file, file.getStartOffset(), size, null);
            }
            try (InputStream in = file.createInputStream()) {
                return copied(in, stated, files, watch);
            } catch (LargeAttachment.TooLarge large) {
                throw new VideoRules.Refused(UNSEEKABLE);
            }
        } finally {
            if (!kept) file.close();
        }
    }

    private static VideoInput copied(InputStream in, long stated, MediaFiles files, LargeAttachment.Watch watch)
            throws IOException {
        MediaData data = LargeAttachment.copy(in, stated, files, MediaFiles.LARGEST, false, watch).data;
        return new VideoInput(null, 0, data.length(), data);
    }

    /** The length of a file that can be read at any place, or -1. */
    private static long seekable(AssetFileDescriptor file) {
        try {
            FileDescriptor descriptor = file.getFileDescriptor();
            if (!OsConstants.S_ISREG(Os.fstat(descriptor).st_mode)) return -1;
            Os.lseek(descriptor, 0, OsConstants.SEEK_CUR);
            long declared = file.getLength();
            long size = declared != AssetFileDescriptor.UNKNOWN_LENGTH ? declared
                    : Os.fstat(descriptor).st_size - file.getStartOffset();
            return size > 0 ? size : -1;
        } catch (ErrnoException notAFile) { return -1; }
    }

    long length() { return length; }

    /** Worker only. The whole of it, as it is. */
    void writeTo(OutputStream out) throws IOException {
        byte[] piece = new byte[64 * 1024];
        for (long at = 0; at < length; ) {
            int read = read(at, piece, 0, piece.length);
            if (read <= 0) throw new IOException("Cut short");
            out.write(piece, 0, read);
            at += read;
        }
    }

    /** A view for one reader, which may close it without closing this. */
    MediaDataSource source() {
        return new MediaDataSource() {
            @Override public int readAt(long position, byte[] into, int start, int count) throws IOException {
                return read(position, into, start, count);
            }
            @Override public long getSize() { return length; }
            @Override public void close() {}
        };
    }

    private synchronized int read(long position, byte[] into, int start, int count) throws IOException {
        if (closed) throw new IOException("Closed");
        if (count == 0) return 0;
        if (position < 0 || position >= length) return -1;
        if (held != null) return held.readAt(position, into, start, count);
        try {
            int read = Os.pread(file.getFileDescriptor(), into, start,
                    (int) Math.min(count, length - position), offset + position);
            return read > 0 ? read : -1;
        } catch (ErrnoException failed) { throw new IOException("Read failed"); }
    }

    @Override public synchronized void close() {
        if (closed) return;
        closed = true;
        if (held != null) held.release();
        if (file != null) {
            try { file.close(); }
            catch (IOException ignored) { /* Only read from. */ }
        }
    }
}
