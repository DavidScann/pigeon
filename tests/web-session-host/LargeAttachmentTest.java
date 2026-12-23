package org.messengpui.nativeapp;

import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.security.MessageDigest;
import java.util.Arrays;

/** Copying a picked file that is too large for memory. Run with a heap smaller than the files. */
public final class LargeAttachmentTest {
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    /** {@code length} bytes of a pattern after {@code head}, none of them held. */
    private static class Made extends InputStream {
        private final byte[] head;
        private final long length;
        long at;

        Made(long length, byte[] head) { this.length = length; this.head = head; }

        static byte of(long at) { return (byte) (at * 31 + (at >>> 16)); }

        @Override public int read() {
            byte[] one = new byte[1];
            return read(one, 0, 1) == 1 ? one[0] & 255 : -1;
        }

        @Override public int read(byte[] into, int offset, int count) {
            if (at >= length) return -1;
            // Less than asked, as a provider may answer.
            int made = (int) Math.min(Math.min(count, 50_000), length - at);
            for (int i = 0; i < made; i++, at++) into[offset + i] = at < head.length ? head[(int) at] : of(at);
            return made;
        }
    }

    private static byte[] box(String name, byte[]... payload) {
        int size = 8;
        for (byte[] part : payload) size += part.length;
        java.nio.ByteBuffer made = java.nio.ByteBuffer.allocate(size);
        made.putInt(size).put(name.getBytes(StandardCharsets.ISO_8859_1));
        for (byte[] part : payload) made.put(part);
        return made.array();
    }

    private static byte[] text(String text) { return text.getBytes(StandardCharsets.ISO_8859_1); }

    /** A movie with a place in it, whose media box is {@code media} bytes long. */
    private static byte[] movieHead(int media) {
        byte[] brands = box("ftyp", text("mp42"), new byte[4], text("isom"));
        byte[] movie = box("moov", box("mvhd", new byte[20]), box("udta", text("+59.9139+010.7522/")),
                box("trak", box("mdia", box("hdlr", new byte[8], text("vide"), new byte[13]))));
        java.nio.ByteBuffer head = java.nio.ByteBuffer.allocate(brands.length + movie.length + 8);
        head.put(brands).put(movie).putInt(media + 8).put(text("mdat"));
        return head.array();
    }

    private static boolean empty(MediaFiles files) {
        String[] names = files.directory.list();
        return names == null || names.length == 0;
    }

    private static Class<?> refused(MediaFiles files, InputStream in, long expected, boolean encrypted) {
        try {
            LargeAttachment.copy(in, expected, files, encrypted).data.release();
            return null;
        } catch (IOException refused) { return refused.getClass(); }
    }

    private static byte[] digest(InputStream in) throws Exception {
        MessageDigest hash = MessageDigest.getInstance("SHA-256");
        byte[] piece = new byte[8192];
        for (int read = in.read(piece); read >= 0; read = in.read(piece)) hash.update(piece, 0, read);
        return hash.digest();
    }

    public static void main(String[] args) throws Exception {
        File root = Files.createTempDirectory("large-attachment").toFile();
        MediaFiles files = new MediaFiles(new File(root, MediaFiles.DIRECTORY));
        try {
            copied(files);
            limits(files);
            cancelled(files);
            room(files);
            movie(files);
            memory(files);
        } finally {
            files.sweep();
            files.directory.delete();
            root.delete();
        }
        System.out.println("LargeAttachmentTest: " + assertions + " assertions passed");
    }

    private static void copied(MediaFiles files) throws Exception {
        long length = LargeAttachment.PLAIN;
        LargeAttachment made = LargeAttachment.copy(new Made(length, new byte[0]), length, files, false);
        check(made.data.length() == length && made.data.bytes() == null, "a large file is held on disk");
        check(made.data.descriptor().valid(), "and can be handed on by its descriptor");
        check(empty(files), "its name is gone at once");
        check(!made.clean, "what cannot be cleaned is warned about");
        check(Arrays.equals(digest(made.data.stream()), digest(new Made(length, new byte[0]))), "byte for byte");
        check(MediaData.held() == length, "and counts while it is held");
        made.data.release();
        check(MediaData.held() == 0, "until it is let go");
        boolean gone = false;
        try { made.data.descriptor(); } catch (IOException released) { gone = true; }
        check(gone, "after which there is nothing to send");

        // One that fits the memory limit stays a file too: the session takes a descriptor.
        LargeAttachment small = LargeAttachment.copy(new Made(100, new byte[0]), -1, files, false);
        check(small.data.bytes() == null && small.data.descriptor().valid(), "always a file");
        small.data.release();
    }

    private static void limits(MediaFiles files) {
        check(LargeAttachment.limit(false) == 25_000_000 && LargeAttachment.limit(true) == 100_000_000, "the limits");
        check(LargeAttachment.takes("video/mp4") && LargeAttachment.takes("application/pdf")
                && !LargeAttachment.takes("image/jpeg") && !LargeAttachment.takes(null), "not pictures");
        Made unread = new Made(10, new byte[0]);
        check(refused(files, unread, LargeAttachment.PLAIN + 1, false) == LargeAttachment.TooLarge.class
                && unread.at == 0, "a stated size over the limit is refused unread");
        check(refused(files, unread, LargeAttachment.ENCRYPTED + 1, true) == LargeAttachment.TooLarge.class,
                "for both routes");
        check(refused(files, new Made(LargeAttachment.PLAIN + 1, new byte[0]), -1, false)
                == LargeAttachment.TooLarge.class && empty(files), "an unstated size is counted");
        check(refused(files, new Made(LargeAttachment.PLAIN + 1, new byte[0]), 10, false)
                == LargeAttachment.TooLarge.class && empty(files), "and so is a wrong one");
        check(refused(files, new Made(0, new byte[0]), 0, false) == IOException.class && empty(files), "empty");
        InputStream broken = new InputStream() {
            private int reads;
            @Override public int read() throws IOException { throw new IOException("gone"); }
            @Override public int read(byte[] into, int offset, int count) throws IOException {
                if (reads++ > 2) throw new IOException("gone");
                return count;
            }
        };
        check(refused(files, broken, -1, false) == IOException.class && empty(files), "a failed read leaves nothing");
        check(MediaData.held() == 0, "and holds nothing");
    }

    private static void cancelled(MediaFiles files) {
        LargeAttachment.Watch watch = new LargeAttachment.Watch();
        Made endless = new Made(LargeAttachment.PLAIN, new byte[0]) {
            @Override public int read(byte[] into, int offset, int count) {
                watch.cancel();
                return super.read(into, offset, count);
            }
        };
        boolean told = false;
        try { LargeAttachment.copy(endless, -1, files, LargeAttachment.PLAIN, false, watch).data.release(); }
        catch (LargeAttachment.Cancelled expected) { told = true; }
        catch (IOException other) { /* Not the one. */ }
        check(told && endless.at <= MediaData.PIECE, "a cancelled copy reads no further");
        check(empty(files) && MediaData.held() == 0, "and leaves nothing");
    }

    private static void room(MediaFiles files) {
        // Refusals gave their room back, or this would not be all of it.
        long whole = files.take(false, MediaFiles.CAP);
        check(whole == MediaFiles.LARGEST, "enough free space for this test");
        long second = files.take(false, MediaFiles.CAP), third = files.take(false, MediaFiles.CAP);
        check(second == MediaFiles.LARGEST && third == MediaFiles.LARGEST, "nothing stays promised after a copy");
        Made unread = new Made(20_000_000, new byte[0]);
        check(refused(files, unread, 20_000_000, false) == LargeAttachment.NoRoom.class && unread.at == 0,
                "no room is said before anything is read");
        MediaFiles.giveBack(third);
        MediaFiles.giveBack(second);
        MediaFiles.giveBack(whole);
        // All but a little of the cap is promised: an unstated size stops where the room ends.
        long most = files.take(false, MediaFiles.CAP), more = files.take(false, MediaFiles.CAP);
        long last = files.take(false, MediaFiles.LARGEST - 1_000_000);
        check(refused(files, new Made(2_000_000, new byte[0]), -1, false) == LargeAttachment.NoRoom.class
                && empty(files), "no more than the room there is");
        MediaFiles.giveBack(last);
        MediaFiles.giveBack(more);
        MediaFiles.giveBack(most);
    }

    /** What a send allocates on the Java side, under a heap smaller than the largest file. */
    private static void memory(MediaFiles files) throws Exception {
        com.sun.management.ThreadMXBean threads =
                (com.sun.management.ThreadMXBean) java.lang.management.ManagementFactory.getThreadMXBean();
        long id = Thread.currentThread().getId();
        // Within the memory limit a file is read as it always was.
        long before = threads.getThreadAllocatedBytes(id);
        check(AttachmentInput.read(new Made(5_000_000, new byte[0]), 5_000_000).length == 5_000_000, "read");
        System.out.println("PEAK java send 5 MB (in memory): "
                + (threads.getThreadAllocatedBytes(id) - before) + " bytes allocated");
        for (int mb : new int[] {25, 100}) {
            int media = mb * 1_000_000 - movieHead(0).length;
            byte[] head = movieHead(media);
            Made in = new Made(head.length + (long) media, head);
            before = threads.getThreadAllocatedBytes(id);
            LargeAttachment made = LargeAttachment.copy(in, head.length + (long) media, files, true);
            long used = threads.getThreadAllocatedBytes(id) - before;
            System.out.println("PEAK java send " + mb + " MB video, copy and clean: " + used + " bytes allocated");
            check(made.data.length() == mb * 1_000_000L && used < 2 << 20, "no more than a few pieces: " + used);
            made.data.release();
        }
    }

    private static void movie(MediaFiles files) throws Exception {
        int media = 20_000_000;
        byte[] head = movieHead(media);
        long length = head.length + media;
        LargeAttachment made = LargeAttachment.copy(new Made(length, head), length, files, true);
        check(made.clean && made.data.length() == length, "a large movie is cleaned where it is");
        byte[] start = made.data.head(head.length + 100);
        String text = new String(start, StandardCharsets.ISO_8859_1);
        check(!text.contains("59.9139") && !text.contains("udta") && text.contains("free"), "the place is gone");
        check(start[head.length + 99] == Made.of(head.length + 99), "the media is as it was");
        made.data.release();
    }
}
