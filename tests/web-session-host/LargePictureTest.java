package org.messengpui.nativeapp;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** A picture too large to send, made smaller. Android's decoder is stood in for; the files are built here. */
public final class LargePictureTest {
    private static int assertions;
    private static final String PLACE = "+59.9139+010.7522/";

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    private static byte[] join(byte[]... parts) {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        for (byte[] part : parts) out.write(part, 0, part.length);
        return out.toByteArray();
    }

    private static byte[] text(String text) { return text.getBytes(StandardCharsets.ISO_8859_1); }

    private static byte[] segment(int marker, byte[] payload) {
        return join(new byte[] {(byte) 0xff, (byte) marker, (byte) ((payload.length + 2) >> 8),
                (byte) (payload.length + 2)}, payload);
    }

    /** A TIFF block with the orientation in it and a place after it. */
    private static byte[] tiff(int turn) {
        ByteBuffer made = ByteBuffer.allocate(8 + 2 + 12 + 4);
        made.put(text("MM")).putShort((short) 42).putInt(8).putShort((short) 1);
        made.putShort((short) 0x112).putShort((short) 3).putInt(1).putShort((short) turn).putShort((short) 0);
        made.putInt(0);
        return join(made.array(), text(PLACE));
    }

    /** What an encoder might write, with everything a file can carry about its maker. */
    private static byte[] encoded(int length) {
        byte[] start = {(byte) 0xff, (byte) 0xd8};
        byte[] head = join(start,
                segment(0xe0, join(text("JFIF\0"), new byte[] {1, 1, 0, 0, 1, 0, 1, 0, 0})),
                segment(0xe1, join(text("Exif\0\0"), tiff(1))),
                segment(0xe2, join(text("ICC_PROFILE\0"), text("maker " + PLACE))),
                segment(0xfe, text(PLACE)),
                segment(0xc0, new byte[] {8, 0, 1, 0, 1, 1, 1, 0x11, 0}),
                segment(0xda, new byte[] {1, 1, 0, 0, 63, 0}));
        byte[] scan = new byte[Math.max(1, length - head.length - 2)];
        Arrays.fill(scan, (byte) 1);
        return join(head, scan, new byte[] {(byte) 0xff, (byte) 0xd9});
    }

    private static final class Fake implements LargePicture.Codec {
        int[] size = {8192, 6144};
        final List<String> decoded = new ArrayList<>();
        int released, writes;
        boolean noPicture, noFrame, noWrite, junk;
        /** The size of what is written at each attempt; the last repeats. */
        int[] lengths = {1000};
        LargeAttachment.Watch cancelOnDecode;

        @Override public int[] size(MediaData file) { return noPicture ? null : size; }

        @Override public LargePicture.Frame decode(MediaData file, int sample, int turn) {
            if (noFrame) return null;
            decoded.add(sample + "/" + turn);
            if (cancelOnDecode != null) cancelOnDecode.cancel();
            return new LargePicture.Frame() {
                @Override public int width() { return size[0] / sample; }
                @Override public int height() { return size[1] / sample; }
                @Override public boolean write(int quality, OutputStream out) {
                    byte[] file = junk ? new byte[100] : encoded(lengths[Math.min(writes, lengths.length - 1)]);
                    writes++;
                    try {
                        // In pieces, as an encoder hands it over.
                        for (int at = 0; at < file.length; at += 4096)
                            out.write(file, at, Math.min(4096, file.length - at));
                    } catch (IOException never) { throw new AssertionError(never); }
                    return !noWrite;
                }
                @Override public void release() { released++; }
            };
        }
    }

    private static MediaData jpegOf(int turn) {
        return MediaData.of(join(new byte[] {(byte) 0xff, (byte) 0xd8},
                segment(0xe1, join(text("Exif\0\0"), tiff(turn))), segment(0xda, new byte[4])));
    }

    private static byte[] chunk(String name, byte[] data) {
        ByteBuffer made = ByteBuffer.allocate(12 + data.length);
        made.putInt(data.length).put(text(name)).put(data).putInt(0);
        return made.array();
    }

    private static MediaData png(byte[]... chunks) {
        return MediaData.of(join(new byte[] {(byte) 0x89, 'P', 'N', 'G', '\r', '\n', 26, '\n'},
                chunk("IHDR", new byte[13]), join(chunks), chunk("IEND", new byte[0])));
    }

    private static byte[] riff(String name, byte[] data) {
        ByteBuffer made = ByteBuffer.allocate(8 + data.length + (data.length & 1)).order(ByteOrder.LITTLE_ENDIAN);
        made.put(text(name)).putInt(data.length).put(data);
        return made.array();
    }

    private static MediaData webp(byte[]... chunks) {
        byte[] body = join(text("WEBP"), join(chunks));
        return MediaData.of(riff("RIFF", body));
    }

    private static Class<?> refused(MediaData file, Fake codec) {
        try {
            LargePicture.make(file, codec, () -> false);
            return null;
        } catch (IOException refused) { return refused.getClass(); }
    }

    public static void main(String[] args) throws Exception {
        sizes();
        upright();
        nothingElse();
        moving();
        unreadable();
        limit();
        cancelled();
        picked();
        memory();
        System.out.println("LargePictureTest: " + assertions + " assertions passed");
    }

    private static void sizes() {
        check(LargePicture.takes("image/jpeg", AttachmentInput.LIMIT + 1L)
                && !LargePicture.takes("image/jpeg", AttachmentInput.LIMIT)
                && !LargePicture.takes("video/mp4", AttachmentInput.LIMIT + 1L)
                && !LargePicture.takes("image/jpeg", -1) && !LargePicture.takes(null, 1L << 30), "large pictures only");
        check(LargePicture.sample(8192, 6144) == 4, "a 50 megapixel picture is read at a quarter");
        check(LargePicture.sample(2000, 2000) == 1 && LargePicture.sample(4000, 3000) == 2, "within the pixels");
        for (int[] phone : new int[][] {{5664, 4248}, {9248, 6936}, {12000, 9000}, {16320, 12240}, {8000, 6000}}) {
            int by = LargePicture.sample(phone[0], phone[1]);
            check(phone[0] / by >= 2000, "a phone's picture keeps 2000 across: " + phone[0] / by);
        }
        check(LargePick.readable("image/jpeg", LargeAttachment.PLAIN) == LargeAttachment.ENCRYPTED
                && LargePick.readable("video/mp4", LargeAttachment.PLAIN) == LargeAttachment.PLAIN
                && LargePick.readable(null, 5) == 5, "a picture is made smaller before a chat's limit is asked");
        check(LargePicture.sample(20000, 100) == 8, "and within the edge");
        long most = 0;
        for (int[] size : new int[][] {{8192, 6144}, {8000, 6000}, {4032, 3024}, {12000, 9000}, {65535, 65535},
                {4097, 1}, {1, 4097}, {2001, 1999}, {16000, 1000}}) {
            int sample = LargePicture.sample(size[0], size[1]);
            long w = (size[0] + sample - 1) / sample, h = (size[1] + sample - 1) / sample;
            check(w <= LargePicture.EDGE && h <= LargePicture.EDGE, "no edge over the bound");
            most = Math.max(most, 2 * 4 * w * h);
        }
        // Two bitmaps at once while it is turned, and the file that is encoded.
        check(most <= 64_000_000, "the bitmaps stay within 64 MB: " + most);
        int sample = LargePicture.sample(8192, 6144);
        System.out.println("PEAK picture 50 MP, two bitmaps while turned: "
                + 2L * 4 * (8192 / sample) * (6144 / sample) + " bytes");
    }

    private static void upright() throws Exception {
        for (Object[] one : new Object[][] {
                {jpegOf(6), "4/6"}, {jpegOf(1), "4/1"},
                {png(chunk("eXIf", tiff(8)), chunk("IDAT", new byte[9])), "4/8"},
                {png(chunk("IDAT", new byte[9]), chunk("eXIf", tiff(3))), "4/3"},
                {webp(riff("VP8 ", new byte[5]), riff("EXIF", tiff(5))), "4/5"},
                {webp(riff("VP8 ", new byte[4]), riff("EXIF", join(text("Exif\0\0"), tiff(7)))), "4/7"},
                {webp(riff("VP8 ", new byte[4])), "4/1"}}) {
            Fake codec = new Fake();
            LargePicture.Made made = LargePicture.make((MediaData) one[0], codec, () -> false);
            check(codec.decoded.equals(Arrays.asList((String) one[1])), "turned as it asks: " + codec.decoded);
            check(made.width == 2048 && made.height == 1536 && codec.released == 1, "its size, and let go");
        }
    }

    private static void nothingElse() throws Exception {
        LargePicture.Made made = LargePicture.make(jpegOf(6), new Fake(), () -> false);
        String file = new String(made.bytes, StandardCharsets.ISO_8859_1);
        check(!file.contains("59.9139") && !file.contains("Exif") && !file.contains("ICC_PROFILE"),
                "no place, no camera block, no profile");
        check(made.bytes[0] == (byte) 0xff && made.bytes[1] == (byte) 0xd8 && made.bytes.length > 100, "a JPEG");
    }

    private static void moving() {
        byte[] gif = join(text("GIF89a"), new byte[20]);
        byte[] flags = new byte[10];
        flags[0] = 2;
        for (MediaData file : new MediaData[] {MediaData.of(gif),
                png(chunk("acTL", new byte[8]), chunk("IDAT", new byte[9])),
                webp(riff("VP8X", flags), riff("VP8 ", new byte[4])),
                webp(riff("ANIM", new byte[6])), webp(riff("ANMF", new byte[20]))}) {
            Fake codec = new Fake();
            check(refused(file, codec) == LargePicture.Moving.class && codec.decoded.isEmpty(),
                    "a moving picture is refused, not sent still");
        }
        // Still pictures with the extended header go on.
        check(refused(webp(riff("VP8X", new byte[10]), riff("VP8 ", new byte[4])), new Fake()) == null, "a still one");
    }

    private static void unreadable() {
        Fake codec = new Fake();
        check(refused(MediaData.of(text("%PDF-1.7 and more")), codec) == LargePicture.Unreadable.class
                && codec.decoded.isEmpty(), "not a picture by its bytes");
        codec.noPicture = true;
        check(refused(jpegOf(1), codec) == LargePicture.Unreadable.class, "no size");
        codec = new Fake();
        codec.size = new int[] {70_000, 10};
        check(refused(jpegOf(1), codec) == LargePicture.Unreadable.class, "no photo is that wide");
        codec = new Fake();
        codec.noFrame = true;
        check(refused(jpegOf(1), codec) == LargePicture.Unreadable.class, "cannot be decoded");
        codec = new Fake();
        codec.noWrite = true;
        check(refused(jpegOf(1), codec) == LargePicture.Unreadable.class && codec.released == 1, "cannot be written");
        codec = new Fake();
        codec.junk = true;
        check(refused(jpegOf(1), codec) == LargePicture.Unreadable.class && codec.released == 1,
                "what cannot be checked is not sent");
        check(refused(png(chunk("IDAT", new byte[9]), new byte[] {0, 0, 9, 9, 'a', 'b', 'c', 'd', 0, 0, 0, 0}),
                new Fake()) == LargePicture.Unreadable.class, "a chunk past the end");
    }

    private static void limit() throws Exception {
        Fake codec = new Fake();
        codec.lengths = new int[] {AttachmentInput.LIMIT + 1, AttachmentInput.LIMIT + 1, 2000};
        LargePicture.Made made = LargePicture.make(jpegOf(1), codec, () -> false);
        check(codec.writes == 3 && codec.decoded.equals(Arrays.asList("4/1")) && made.bytes.length < 8 << 20,
                "a lower quality first");
        codec = new Fake();
        codec.lengths = new int[] {AttachmentInput.LIMIT + 1, AttachmentInput.LIMIT + 1,
                AttachmentInput.LIMIT + 1, 2000};
        made = LargePicture.make(jpegOf(1), codec, () -> false);
        check(codec.decoded.equals(Arrays.asList("4/1", "8/1")) && codec.released == 2 && made.width == 1024,
                "then smaller");
        codec = new Fake();
        codec.lengths = new int[] {AttachmentInput.LIMIT + 1};
        check(refused(jpegOf(1), codec) == LargePicture.Unreadable.class && codec.released == codec.decoded.size()
                && codec.decoded.size() == 3, "and refused rather than sent over the limit");
    }

    private static void cancelled() throws Exception {
        Fake codec = new Fake();
        LargeAttachment.Watch watch = new LargeAttachment.Watch();
        codec.cancelOnDecode = watch;
        boolean stopped = false;
        try { LargePicture.make(jpegOf(1), codec, watch::cancelled); }
        catch (LargeAttachment.Cancelled given) { stopped = true; }
        check(stopped && codec.writes == 0 && codec.released == 1, "given up between the steps");
    }

    /** {@code length} bytes that begin with {@code head}, none of the rest held. */
    private static java.io.InputStream stream(byte[] head, long length) {
        return new java.io.InputStream() {
            long at;
            @Override public int read() {
                byte[] one = new byte[1];
                return read(one, 0, 1) == 1 ? one[0] & 255 : -1;
            }
            @Override public int read(byte[] into, int offset, int count) {
                if (at >= length) return -1;
                int made = (int) Math.min(count, length - at);
                for (int i = 0; i < made; i++, at++) into[offset + i] = at < head.length ? head[(int) at] : 0;
                return made;
            }
        };
    }

    private static LargePick pick(MediaFiles files, byte[] head, String mime, long length, long limit, Fake codec,
            LargeAttachment.Watch watch) throws IOException {
        return LargePick.read(stream(head, length), length, "IMG_1.PNG", mime, files, limit, true, codec, watch);
    }

    private static boolean nothingLeft(MediaFiles files) {
        String[] names = files.directory.list();
        return MediaData.held() == 0 && (names == null || names.length == 0);
    }

    private static void picked() throws Exception {
        File root = java.nio.file.Files.createTempDirectory("large-pick").toFile();
        MediaFiles files = new MediaFiles(new File(root, MediaFiles.DIRECTORY));
        byte[] photo = join(new byte[] {(byte) 0xff, (byte) 0xd8},
                segment(0xe1, join(text("Exif\0\0"), tiff(6))), segment(0xda, new byte[4]));
        long length = 12_000_000;
        Fake codec = new Fake();
        LargeAttachment.Watch watch = new LargeAttachment.Watch();
        LargePick made = pick(files, photo, "image/jpeg", length, LargeAttachment.PLAIN, codec, watch);
        check(made.picture != null && made.held == null && made.clean && made.original == length
                && made.width == 2048 && made.height == 1536, "made smaller, in memory");
        check(made.name.equals("IMG_1.jpg") && made.mime.equals("image/jpeg"), "named for what it is now");
        check(made.smaller("12 MB").equals("Made smaller to 2048 \u00d7 1536 from 12 MB."), made.smaller("12 MB"));
        check(codec.decoded.equals(Arrays.asList("4/6")) && nothingLeft(files), "the copy is gone");
        check(watch.progress()[0] == length && watch.progress()[1] == length, "the copy says how far it is");

        for (Object[] bad : new Object[][] {{text("GIF89a"), LargePicture.Moving.class},
                {text("not a picture"), LargePicture.Unreadable.class}}) {
            Class<?> failed = null;
            try { pick(files, (byte[]) bad[0], "image/png", length, LargeAttachment.PLAIN, new Fake(), null); }
            catch (IOException refused) { failed = refused.getClass(); }
            check(failed == bad[1] && nothingLeft(files), "refused, never sent as it is, and nothing left");
        }

        boolean over = false;
        try { pick(files, photo, "image/jpeg", LargeAttachment.PLAIN + 1, LargeAttachment.PLAIN, new Fake(), null); }
        catch (LargeAttachment.TooLarge refused) { over = true; }
        check(over && nothingLeft(files), "a picture over the chat's limit is refused unread");

        LargeAttachment.Watch given = new LargeAttachment.Watch();
        given.cancel();
        boolean stopped = false;
        try { pick(files, photo, "image/jpeg", length, LargeAttachment.PLAIN, new Fake(), given); }
        catch (LargeAttachment.Cancelled cancelled) { stopped = true; }
        check(stopped && nothingLeft(files), "a copy that is given up leaves nothing");

        LargePick video = pick(files, text("plain bytes"), "video/mp4", length, LargeAttachment.PLAIN, new Fake(), null);
        check(video.held != null && video.picture == null && video.held.length() == length && !video.clean
                && video.name.equals("IMG_1.PNG") && video.smaller("x") == null, "anything else stays a file");
        video.held.release();
        check(nothingLeft(files), "until it is let go");

        long limit = LargeAttachment.PLAIN;
        check(LargePick.refusal(new LargeAttachment.Cancelled(), limit) == null, "giving up needs no words");
        check(LargePick.refusal(new LargeAttachment.TooLarge(), limit).contains("25 MB")
                && LargePick.refusal(new LargeAttachment.TooLarge(), LargeAttachment.ENCRYPTED).contains("100 MB"),
                "the limit that applies");
        check(LargePick.refusal(new LargePicture.Moving(), limit).contains("Animated")
                && LargePick.refusal(new LargePicture.Unreadable(), limit).contains("wasn\u2019t sent")
                && LargePick.refusal(new LargeAttachment.NoRoom(), limit).contains("space")
                && LargePick.refusal(new IOException(), limit) != null, "each says why");
        files.directory.delete();
        root.delete();
    }

    /** What the steps around the decoder allocate does not grow with the file. */
    private static void memory() throws Exception {
        com.sun.management.ThreadMXBean threads =
                (com.sun.management.ThreadMXBean) java.lang.management.ManagementFactory.getThreadMXBean();
        long id = Thread.currentThread().getId();
        File directory = java.nio.file.Files.createTempDirectory("large-picture").toFile();
        for (int mb : new int[] {25, 100}) {
            File file = new File(directory, "picture");
            try (OutputStream out = new FileOutputStream(file)) {
                out.write(new byte[] {(byte) 0x89, 'P', 'N', 'G', '\r', '\n', 26, '\n'});
                out.write(chunk("IHDR", new byte[13]));
                byte[] data = chunk("IDAT", new byte[1 << 20]);
                for (int i = 0; i < mb; i++) out.write(data);
                out.write(chunk("IEND", new byte[0]));
            }
            MediaData held = MediaData.take(file);
            Fake codec = new Fake();
            long before = threads.getThreadAllocatedBytes(id);
            LargePicture.Made made = LargePicture.make(held, codec, () -> false);
            long used = threads.getThreadAllocatedBytes(id) - before;
            System.out.println("PEAK java picture " + mb + " MB file, around the decoder: " + used
                    + " bytes allocated");
            check(made.width == 2048, "made");
            check(used < 2 << 20, "no more than the scan and the encoded file: " + used);
            held.release();
        }
        directory.delete();
    }
}
