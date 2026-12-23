package org.messengpui.nativeapp;

import java.io.IOException;
import java.io.OutputStream;
import java.util.Arrays;
import java.util.function.BooleanSupplier;

/**
 * A picture too large to send as it is, made smaller on the phone: a JPEG, upright, with nothing in it but the
 * picture, so that no location can be left. One that cannot be read is refused, and so is a moving one; neither
 * is ever sent as it is. No Android types; the decoder is handed in, and a host test stands in for it.
 *
 * <p>Memory: the file stays on disk. The picture is decoded at a sample that leaves at most {@link #PIXELS}
 * pixels, 16 MB at four bytes, and turning it upright holds two of them for a moment, 32 MB. What is encoded
 * is held to the attachment limit.
 *
 * <p>Implementation choices: the longest edge, the number of pixels and the qualities.
 */
final class LargePicture {
    static final int EDGE = 4096;
    /** Enough that halving never leaves less than 2 million, however large the picture. */
    static final long PIXELS = 8_000_000;
    /** A side longer than this is no photo. */
    private static final int SIDE = 65_535;
    private static final int[] QUALITIES = {90, 80, 70};
    /** Enough of a JPEG to reach the block that says which way up it is. */
    private static final int HEAD = 256 * 1024;

    static final class Moving extends IOException {}

    static final class Unreadable extends IOException {}

    interface Codec {
        /** The stored width and height, or null when it is no picture. */
        int[] size(MediaData file);
        /** Decoded at {@code sample} and turned upright as the orientation {@code turn}, 1 to 8, asks; or null. */
        Frame decode(MediaData file, int sample, int turn);
    }

    /** A decoded picture. */
    interface Frame {
        int width();
        int height();
        /** Writes it as a JPEG, over white where it is clear. */
        boolean write(int quality, OutputStream out);
        void release();
    }

    static final class Made {
        final byte[] bytes;
        final int width, height;

        Made(byte[] bytes, int width, int height) {
            this.bytes = bytes;
            this.width = width;
            this.height = height;
        }
    }

    private LargePicture() {}

    /** Whether a picked file of this type and size is made smaller. */
    static boolean takes(String mime, long size) {
        return mime != null && mime.startsWith("image/") && size > AttachmentInput.LIMIT;
    }

    /** The smallest power of two that keeps both edges within {@link #EDGE} and the pixels within {@link #PIXELS}. */
    static int sample(int width, int height) {
        int sample = 1;
        while (true) {
            long w = (width + sample - 1) / sample, h = (height + sample - 1) / sample;
            if (w <= EDGE && h <= EDGE && w * h <= PIXELS) return sample;
            sample *= 2;
        }
    }

    /**
     * Worker only. The smaller picture. The caller keeps {@code file} and owns the bytes that come back.
     *
     * @throws Moving for an animated picture
     * @throws Unreadable for anything else that cannot be made into a picture
     */
    static Made make(MediaData file, Codec codec, BooleanSupplier cancelled) throws IOException {
        String type = MediaCleaner.imageType(file.head(16));
        if ("image/gif".equals(type)) throw new Moving();
        if (type == null) throw new Unreadable();
        int turn;
        if ("image/png".equals(type)) turn = png(file);
        else if ("image/webp".equals(type)) turn = webp(file);
        else turn = MediaCleaner.turn(file.head(HEAD));
        int[] size = codec.size(file);
        if (size == null || size[0] <= 0 || size[1] <= 0 || size[0] > SIDE || size[1] > SIDE) throw new Unreadable();
        int first = sample(size[0], size[1]);
        // One too large even at the lowest quality is halved, at most twice.
        for (int sample = first; sample <= first * 4; sample *= 2) {
            check(cancelled);
            Frame frame = codec.decode(file, sample, turn);
            if (frame == null) throw new Unreadable();
            try {
                for (int quality : QUALITIES) {
                    check(cancelled);
                    Bounded out = new Bounded();
                    byte[] written;
                    try {
                        if (!frame.write(quality, out)) throw new Unreadable();
                        written = out.bytes();
                    } finally {
                        out.wipe();
                    }
                    if (written == null) continue;
                    MediaCleaner.Cleaned bare = MediaCleaner.bare(written);
                    if (bare == null || bare.bytes != written) Arrays.fill(written, (byte) 0);
                    if (bare == null) throw new Unreadable();
                    return new Made(bare.bytes, frame.width(), frame.height());
                }
            } finally {
                frame.release();
            }
        }
        throw new Unreadable();
    }

    private static void check(BooleanSupplier cancelled) throws IOException {
        if (cancelled.getAsBoolean()) throw new LargeAttachment.Cancelled();
    }

    /** Which way up a PNG asks to be; refuses one that moves. Only the chunk headers are read. */
    private static int png(MediaData file) throws IOException {
        byte[] header = new byte[8];
        int turn = 1;
        boolean picture = false;
        for (long at = 8; at + 12 <= file.length();) {
            read(file, at, header);
            long length = number(header, 0, false);
            if (length > file.length() - at - 12) throw new Unreadable();
            if (is(header, 4, "IDAT")) picture = true;
            // An animation is announced before the first picture.
            else if (!picture && is(header, 4, "acTL")) throw new Moving();
            else if (is(header, 4, "eXIf")) turn = turned(file, at + 8, length);
            else if (is(header, 4, "IEND")) break;
            at += 12 + length;
        }
        return turn;
    }

    /** The same for a WebP. */
    private static int webp(MediaData file) throws IOException {
        byte[] header = new byte[8];
        int turn = 1;
        for (long at = 12; at + 8 <= file.length();) {
            read(file, at, header);
            long length = number(header, 4, true);
            if (length > file.length() - at - 8) break;
            if (is(header, 0, "ANIM") || is(header, 0, "ANMF")) throw new Moving();
            if (is(header, 0, "VP8X") && length >= 1) {
                byte[] flags = new byte[1];
                read(file, at + 8, flags);
                if ((flags[0] & 2) != 0) throw new Moving();
            } else if (is(header, 0, "EXIF")) turn = turned(file, at + 8, length);
            at += 8 + length + (length & 1);
        }
        return turn;
    }

    /** The orientation in an EXIF block, 1 when it cannot be read. */
    private static int turned(MediaData file, long at, long length) throws IOException {
        byte[] block = new byte[(int) Math.min(length, HEAD)];
        read(file, at, block);
        // Some writers put the JPEG name before the block.
        int skip = block.length >= 6 && is(block, 0, "Exif") ? 6 : 0;
        return Math.max(1, MediaCleaner.orientation(block, skip, block.length - skip));
    }

    private static void read(MediaData file, long at, byte[] into) throws IOException {
        for (int done = 0; done < into.length;) {
            int read = file.readAt(at + done, into, done, into.length - done);
            if (read <= 0) throw new Unreadable();
            done += read;
        }
    }

    private static long number(byte[] from, int at, boolean little) {
        long value = 0;
        for (int i = 0; i < 4; i++) value = value << 8 | from[at + (little ? 3 - i : i)] & 255;
        return value;
    }

    private static boolean is(byte[] from, int at, String name) {
        for (int i = 0; i < name.length(); i++) if (from[at + i] != (byte) name.charAt(i)) return false;
        return true;
    }

    /** Holds up to the attachment limit, and notes when more was offered. */
    private static final class Bounded extends OutputStream {
        private byte[] held = new byte[256 * 1024];
        private int size;
        private boolean over;

        @Override public void write(int value) { write(new byte[] {(byte) value}, 0, 1); }

        @Override public void write(byte[] from, int offset, int length) {
            if (over || length > AttachmentInput.LIMIT - size) {
                over = true;
                return;
            }
            if (size + length > held.length) {
                byte[] old = held;
                held = Arrays.copyOf(old, Math.min(AttachmentInput.LIMIT, Math.max(size + length, old.length * 2)));
                Arrays.fill(old, (byte) 0);
            }
            System.arraycopy(from, offset, held, size, length);
            size += length;
        }

        byte[] bytes() { return over || size == 0 ? null : Arrays.copyOf(held, size); }

        void wipe() { Arrays.fill(held, (byte) 0); }
    }
}
