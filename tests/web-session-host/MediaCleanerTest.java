package org.messengpui.nativeapp;

import java.io.ByteArrayOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Random;
import java.util.zip.CRC32;
import java.util.zip.Deflater;

/**
 * The metadata remover on small files made here. Every entry that must go carries {@link #SECRET}, so that one
 * search of the output shows whether any of them is left.
 */
public final class MediaCleanerTest {
    private static final String SECRET = "59.9139N";
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    public static void main(String[] args) throws Exception {
        jpegExif();
        jpegPixels();
        jpegSegments();
        jpegRefused();
        pngFiles();
        webp();
        movie();
        movieRefused();
        otherTypes();
        manyParts();
        damaged();
        System.out.println("MediaCleanerTest: " + assertions + " assertions passed");
    }

    // ---- helpers --------------------------------------------------------------------------------

    private static byte[] join(Object... parts) {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        for (Object part : parts) {
            if (part instanceof byte[]) out.write((byte[]) part, 0, ((byte[]) part).length);
            else if (part instanceof Integer) out.write((Integer) part);
            else {
                byte[] text = ((String) part).getBytes(StandardCharsets.ISO_8859_1);
                out.write(text, 0, text.length);
            }
        }
        return out.toByteArray();
    }

    private static byte[] be(long value, int count) {
        byte[] made = new byte[count];
        for (int i = 0; i < count; i++) made[count - 1 - i] = (byte) (value >>> 8 * i);
        return made;
    }

    private static byte[] le(long value, int count) {
        byte[] made = new byte[count];
        for (int i = 0; i < count; i++) made[i] = (byte) (value >>> 8 * i);
        return made;
    }

    private static int find(byte[] all, byte[] part) {
        for (int i = 0; i <= all.length - part.length; i++) {
            if (Arrays.equals(Arrays.copyOfRange(all, i, i + part.length), part)) return i;
        }
        return -1;
    }

    private static boolean has(byte[] all, String text) { return find(all, text.getBytes(StandardCharsets.ISO_8859_1)) >= 0; }

    /** The way for a file too large to copy changes a movie to the same bytes, or not at all. */
    private static void inPlace(byte[] file, String what) {
        java.nio.ByteBuffer mapped = java.nio.ByteBuffer.allocateDirect(file.length);
        mapped.put(file).flip();
        MediaCleaner.Cleaned copied = MediaCleaner.parse(file);
        Boolean whole = MediaCleaner.cleanMovie(mapped);
        byte[] after = new byte[file.length];
        mapped.get(after);
        if (file.length < 12 || !"ftyp".equals(new String(file, 4, 4, StandardCharsets.ISO_8859_1))) {
            check(whole == null && Arrays.equals(after, file), what + ": only a movie is changed in place");
        } else if (copied == null) {
            check(whole == null && Arrays.equals(after, file), what + ": refused in place, and left alone");
        } else {
            check(whole != null && whole == copied.whole && Arrays.equals(after, copied.bytes),
                    what + ": the same in place");
        }
    }

    private static MediaCleaner.Cleaned cleaned(byte[] file, String what) {
        inPlace(file, what);
        byte[] copy = file.clone();
        MediaCleaner.Cleaned made = MediaCleaner.parse(file);
        check(made != null, what + " is cleaned");
        check(Arrays.equals(file, copy), what + ": the input is not changed");
        check(!has(made.bytes, SECRET), what + ": nothing of the entries is left");
        MediaCleaner.Cleaned again = MediaCleaner.parse(made.bytes);
        check(again != null && again.bytes == made.bytes && again.whole == made.whole,
                what + ": the output parses and has nothing more to remove");
        return made;
    }

    private static void refused(byte[] file, String what) {
        inPlace(file, what);
        check(MediaCleaner.parse(file) == null, what + " is not cleaned");
    }

    // ---- JPEG -----------------------------------------------------------------------------------

    private static byte[] segment(int marker, Object... payload) {
        byte[] data = join(payload);
        return join(0xff, marker, be(data.length + 2, 2), data);
    }

    /** A TIFF block with a camera name, an orientation and a place, in either byte order. */
    private static byte[] exif(boolean little, int orientation) {
        java.util.function.BiFunction<Long, Integer, byte[]> n = (v, c) -> little ? le(v, c) : be(v, c);
        // IFD0 at 8 with three entries, then the camera name, then the place's own directory.
        int make = 8 + 2 + 3 * 12 + 4, gps = make + 16, value = gps + 2 + 12 + 4;
        return join(little ? "II" : "MM", n.apply(42L, 2), n.apply(8L, 4), n.apply(3L, 2),
                n.apply(0x10fL, 2), n.apply(2L, 2), n.apply(16L, 4), n.apply((long) make, 4),
                n.apply(0x112L, 2), n.apply(3L, 2), n.apply(1L, 4), n.apply((long) orientation, 2), n.apply(0L, 2),
                n.apply(0x8825L, 2), n.apply(4L, 2), n.apply(1L, 4), n.apply((long) gps, 4),
                n.apply(0L, 4),
                "Camera " + SECRET + "\0",
                n.apply(1L, 2), n.apply(2L, 2), n.apply(2L, 2), n.apply(9L, 4), n.apply((long) value, 4), n.apply(0L, 4),
                SECRET + "\0");
    }

    private static final byte[] SOI = {(byte) 0xff, (byte) 0xd8}, EOI = {(byte) 0xff, (byte) 0xd9};
    private static final byte[] TABLES = join(segment(0xdb, 0, new byte[64]), segment(0xc0, 8, 0, 1, 0, 1, 1, 1, 0x11, 0),
            segment(0xc4, 0, new byte[16]));
    /** A scan with a stuffed byte and a restart marker in the coded data. */
    private static final byte[] SCAN = join(segment(0xda, 1, 1, 0, 0, 63, 0), 0x12, 0xff, 0x00, 0x34, 0xff, 0xd0, 0x56);

    private static byte[] jpeg(byte[]... segments) {
        return join(SOI, join((Object[]) segments), TABLES, SCAN, EOI);
    }

    private static int orientationOf(byte[] file) {
        int at = find(file, "Exif\0\0".getBytes(StandardCharsets.ISO_8859_1));
        if (at < 0) return 1;
        byte[] rest = Arrays.copyOfRange(file, at + 6, file.length);
        check(rest[0] == 'M' && rest[1] == 'M' && rest[3] == 42, "our block is a TIFF header");
        check(rest[9] == 1 && rest[10] == 1 && rest[11] == 0x12, "with one entry, the orientation");
        return rest[19];
    }

    private static void jpegExif() {
        for (boolean little : new boolean[] {true, false}) {
            for (int turn = 1; turn <= 8; turn++) {
                String what = (little ? "little" : "big") + "-endian EXIF, orientation " + turn;
                byte[] file = jpeg(segment(0xe1, "Exif\0\0", exif(little, turn)));
                check(has(file, SECRET), "the file starts with a place");
                check(MediaCleaner.turn(file) == turn, what + " is read from the header");
                MediaCleaner.Cleaned made = cleaned(file, what);
                check(made.whole, what + " leaves nothing to warn about");
                check(orientationOf(made.bytes) == turn, what + " keeps the orientation");
                check(has(made.bytes, "Exif") == (turn != 1), what + ": a block only when it turns the picture");
                check(find(made.bytes, join(TABLES, SCAN, EOI)) > 0, what + " keeps the picture's bytes as they were");
            }
        }
        MediaCleaner.Cleaned none = cleaned(jpeg(segment(0xe1, "Exif\0\0MM", be(42, 2), be(8, 4), be(0, 2), be(0, 4))),
                "EXIF without an orientation");
        check(Arrays.equals(none.bytes, jpeg()), "leaves only the picture");
        MediaCleaner.Cleaned odd = cleaned(jpeg(segment(0xe1, "Exif\0\0", exif(false, 9))), "an orientation out of range");
        check(!has(odd.bytes, "Exif"), "is shown as stored, so no block");
        // The first EXIF block is the one viewers read.
        MediaCleaner.Cleaned two = cleaned(jpeg(segment(0xe1, "Exif\0\0", exif(true, 6)),
                segment(0xe1, "Exif\0\0", exif(true, 3))), "two EXIF blocks");
        check(MediaCleaner.turn(two.bytes) == 6 && MediaCleaner.turn(jpeg()) == 1 && MediaCleaner.turn(odd.bytes) == 1,
                "and so does ours");
        byte[] whole = jpeg(segment(0xe0, "JFIF\0", new byte[9]), segment(0xe1, "Exif\0\0", exif(true, 6)));
        for (int cut = 0; cut <= whole.length; cut++) {
            int turn = MediaCleaner.turn(Arrays.copyOf(whole, cut));
            check(turn == 1 || turn == 6 && cut < whole.length || cut == whole.length, "a cut header never fails");
        }
        check(MediaCleaner.turn(png()) == 1 && MediaCleaner.turn(new byte[0]) == 1, "only a JPEG is asked");
        check(orientationOf(two.bytes) == 6 && two.bytes.length == jpeg().length + 36, "one block, from the first");
    }

    /** A picture from the platform's own encoder, with entries put in, decodes to the same pixels after. */
    private static void jpegPixels() throws Exception {
        for (int type : new int[] {java.awt.image.BufferedImage.TYPE_INT_RGB, java.awt.image.BufferedImage.TYPE_BYTE_GRAY}) {
            java.awt.image.BufferedImage picture = new java.awt.image.BufferedImage(40, 24, type);
            for (int y = 0; y < 24; y++) {
                for (int x = 0; x < 40; x++) picture.setRGB(x, y, x * 6 << 16 | y * 10 << 8 | (x ^ y));
            }
            ByteArrayOutputStream written = new ByteArrayOutputStream();
            check(javax.imageio.ImageIO.write(picture, "jpg", written), "the platform writes a JPEG");
            byte[] plain = written.toByteArray();
            byte[] file = join(SOI, segment(0xe1, "Exif\0\0", exif(true, 6)), segment(0xfe, SECRET),
                    segment(0xed, SECRET), Arrays.copyOfRange(plain, 2, plain.length), SECRET);
            byte[] made = cleaned(file, "a real JPEG").bytes;
            java.awt.image.BufferedImage before = javax.imageio.ImageIO.read(new java.io.ByteArrayInputStream(plain));
            java.awt.image.BufferedImage after = javax.imageio.ImageIO.read(new java.io.ByteArrayInputStream(made));
            check(Arrays.equals(before.getRGB(0, 0, 40, 24, null, 0, 40), after.getRGB(0, 0, 40, 24, null, 0, 40)),
                    "the same pixels");
            check(orientationOf(made) == 6, "and the same way up");
        }
    }

    private static void jpegSegments() {
        byte[] jfif = segment(0xe0, "JFIF\0", 1, 2, 1, 0, 72, 0, 72, 0, 0);
        byte[] icc1 = segment(0xe2, "ICC_PROFILE\0", 1, 2, "profile part one");
        byte[] icc2 = segment(0xe2, "ICC_PROFILE\0", 2, 2, "profile part two");
        byte[] adobe = segment(0xee, "Adobe", 0, 100, 0, 0, 0, 0, 1);
        byte[] file = jpeg(segment(0xe0, "JFIF\0", 1, 2, 1, 0, 72, 0, 72, 1, 1, "RGB"),
                segment(0xe0, "JFXX\0", 0x10, "thumb " + SECRET),
                segment(0xe1, "http://ns.adobe.com/xap/1.0/\0<x:xmpmeta>" + SECRET),
                segment(0xe1, "http://ns.adobe.com/xmp/extension/\0" + SECRET),
                icc1, icc2,
                segment(0xe2, "MPF\0" + SECRET),
                segment(0xed, "Photoshop 3.0\0 8BIM IPTC " + SECRET),
                segment(0xe4, SECRET), segment(0xeb, "JP c2pa " + SECRET),
                segment(0xfe, "comment " + SECRET),
                segment(0xee, "Adobe", 0, 100, 0, 0, 0, 0, 1, SECRET));
        MediaCleaner.Cleaned made = cleaned(file, "all kinds of segments");
        check(Arrays.equals(made.bytes, jpeg(jfif, icc1, icc2, adobe)),
                "keeps the header without a thumbnail, both halves of the profile and the colour transform");

        // Progressive: more tables and scans, and segments between them.
        byte[] second = join(segment(0xc4, 1, new byte[16]), segment(0xda, 1, 1, 0, 1, 63, 0), 0x77, 0xff, 0x00);
        byte[] progressive = join(SOI, TABLES, SCAN, segment(0xfe, SECRET), segment(0xed, SECRET), second, EOI);
        check(Arrays.equals(cleaned(progressive, "a progressive file").bytes, join(SOI, TABLES, SCAN, second, EOI)),
                "both scans stay, with what is between them removed");
        // A fill byte before a marker is allowed.
        cleaned(join(SOI, 0xff, segment(0xfe, SECRET), TABLES, SCAN, 0xff, EOI), "fill bytes");
        // A motion photo, or a second picture with its own EXIF, follows the end.
        byte[] trailer = join(jpeg(), SOI, segment(0xe1, "Exif\0\0", exif(true, 1)), TABLES, SCAN, EOI, "mp4 " + SECRET);
        check(Arrays.equals(cleaned(trailer, "data after the picture").bytes, jpeg()), "is left out");
        check(MediaCleaner.parse(jpeg()).bytes.length == jpeg().length, "a clean file is as it was");
    }

    private static void jpegRefused() {
        refused(join(SOI, TABLES, SCAN), "a picture without an end");
        refused(join(SOI, TABLES, EOI), "a picture without a scan");
        refused(join(SOI, SCAN, EOI), "a scan without a frame");
        refused(join(SOI, 0xff, 0xe1, be(400, 2), "Exif\0\0", TABLES, SCAN, EOI), "a segment longer than the file");
        refused(join(SOI, 0xff, 0xfe, be(1, 2), TABLES, SCAN, EOI), "a length below two");
        refused(join(SOI, 0xff, 0x02, be(2, 2), TABLES, SCAN, EOI), "a reserved marker");
        refused(join(SOI, "junk", TABLES, SCAN, EOI), "bytes that are no marker");
        refused(jpeg(segment(0xe1, "Exif\0\0XX", be(42, 2), be(8, 4))), "EXIF in no byte order");
        refused(jpeg(segment(0xe1, "Exif\0\0MM", be(42, 2), be(4000, 4), be(0, 2))), "a directory outside the block");
        refused(jpeg(segment(0xe1, "Exif\0\0MM", be(42, 2), be(8, 4), be(500, 2))), "more entries than fit");
        refused(jpeg(segment(0xe1, "Exif\0\0MM", be(42, 2), be(0xfffffffcL, 4))), "a directory offset near the top");
        refused(jpeg(segment(0xe1, "Exif\0\0MM", be(42, 2), be(8, 4), be(1, 2),
                be(0x112, 2), be(2, 2), be(1, 4), be(6, 4))), "an orientation of another type");
    }

    // ---- PNG ------------------------------------------------------------------------------------

    private static byte[] chunk(String name, Object... payload) {
        byte[] data = join(payload), named = join(name, data);
        CRC32 crc = new CRC32();
        crc.update(named);
        return join(be(data.length, 4), named, be(crc.getValue(), 4));
    }

    private static byte[] deflate(byte[] data) {
        Deflater deflater = new Deflater();
        deflater.setInput(data);
        deflater.finish();
        byte[] out = new byte[data.length + 64];
        int size = deflater.deflate(out);
        deflater.end();
        return Arrays.copyOf(out, size);
    }

    private static final byte[] PNG = join(0x89, "PNG\r\n\u001a\n");
    private static final byte[] IHDR = chunk("IHDR", be(1, 4), be(1, 4), 8, 2, 0, 0, 0);
    private static final byte[] IDAT = chunk("IDAT", deflate(new byte[] {0, 10, 20, 30}));
    private static final byte[] IEND = chunk("IEND");

    private static byte[] png(byte[]... chunks) { return join(PNG, IHDR, join((Object[]) chunks), IDAT, IEND); }

    private static void pngFiles() throws Exception {
        byte[] colour = join(chunk("iCCP", "profile\0\0", deflate("icc".getBytes())), chunk("sRGB", 0),
                chunk("gAMA", be(45455, 4)), chunk("pHYs", be(2835, 4), be(2835, 4), 1), chunk("tRNS", be(0, 6)));
        byte[] file = join(png(colour, chunk("tEXt", "Comment\0" + SECRET), chunk("zTXt", "Raw profile type exif\0\0" + SECRET),
                chunk("iTXt", "XML:com.adobe.xmp\0\0\0\0\0" + SECRET), chunk("tIME", be(2026, 2), 1, 1, 0, 0, 0),
                chunk("eXIf", exif(true, 1)), chunk("caBX", SECRET), chunk("prVt", SECRET)), "after the end " + SECRET);
        MediaCleaner.Cleaned made = cleaned(file, "a PNG with text and EXIF");
        check(made.whole && Arrays.equals(made.bytes, png(colour)), "keeps what changes how it looks, and nothing after");
        for (int turn = 2; turn <= 8; turn++) {
            byte[] turned = cleaned(png(chunk("eXIf", exif(turn % 2 == 0, turn))), "a turned PNG").bytes;
            byte[] ours = {'M', 'M', 0, 42, 0, 0, 0, 8, 0, 1, 1, 0x12, 0, 3, 0, 0, 0, 1, 0, (byte) turn, 0, 0, 0, 0, 0, 0};
            check(Arrays.equals(turned, png(chunk("eXIf", ours))), "keeps orientation " + turn + ", with a right CRC");
        }
        byte[] animated = join(PNG, IHDR, chunk("acTL", be(2, 4), be(0, 4)), chunk("fcTL", new byte[26]), IDAT,
                chunk("fcTL", new byte[26]), chunk("fdAT", be(2, 4), deflate(new byte[] {0, 1, 2, 3})), IEND);
        check(cleaned(animated, "an animated PNG").bytes == animated, "needs no change");
        // The platform decoder still gives the same pixel.
        java.awt.image.BufferedImage before = javax.imageio.ImageIO.read(new java.io.ByteArrayInputStream(png(
                chunk("tEXt", "Comment\0" + SECRET))));
        java.awt.image.BufferedImage after = javax.imageio.ImageIO.read(new java.io.ByteArrayInputStream(
                cleaned(png(chunk("tEXt", "Comment\0" + SECRET)), "a readable PNG").bytes));
        check(before.getRGB(0, 0) == after.getRGB(0, 0) && (after.getRGB(0, 0) & 0xffffff) == 0x0a141e, "the same pixel");

        byte[] wrong = png(chunk("tEXt", "Comment\0x"));
        wrong[wrong.length - IEND.length - IDAT.length - 1] ^= 1;
        refused(wrong, "a wrong CRC");
        refused(join(PNG, IHDR, IDAT), "no end chunk");
        refused(join(PNG, IHDR, IEND), "no picture chunk");
        refused(join(PNG, IDAT, IEND), "no header first");
        refused(join(PNG, IHDR, IHDR, IDAT, IEND), "two headers");
        refused(png(chunk("ABCD", 1)), "an unknown chunk a decoder must understand");
        refused(png(chunk("eXIf", "nonsense")), "EXIF that cannot be read");
        refused(join(PNG, IHDR, be(0xfffffff0L, 4), "tEXt", new byte[8]), "a length near the top");
        refused(png(chunk("te\0t", 1)), "a chunk name that is not letters");
    }

    // ---- WebP -----------------------------------------------------------------------------------

    private static byte[] riff(String name, Object... payload) {
        byte[] data = join(payload);
        return join(name, le(data.length, 4), data, data.length % 2 == 1 ? new byte[1] : new byte[0]);
    }

    private static byte[] webpFile(byte[]... chunks) {
        byte[] all = join("WEBP", join((Object[]) chunks));
        return join("RIFF", le(all.length, 4), all);
    }

    private static byte[] extended(int flags) { return riff("VP8X", flags, 0, 0, 0, le(0, 3), le(0, 3)); }

    private static void webp() {
        byte[] icc = riff("ICCP", "profile"), image = riff("VP8L", 0x2f, "coded"), alpha = riff("ALPH", "a");
        byte[] anim = riff("ANIM", le(0, 4), le(0, 2));
        byte[] frame = riff("ANMF", new byte[16], riff("VP8 ", "frame one"));
        byte[] dirty = riff("ANMF", new byte[16], riff("XMP ", SECRET), riff("VP8 ", "frame one"), riff("junk", SECRET));

        byte[] file = join(webpFile(extended(0x20 | 0x08 | 0x04), icc, image, riff("EXIF", exif(true, 1)),
                riff("XMP ", "<x>" + SECRET), riff("PRIV", SECRET)), "trailing " + SECRET);
        MediaCleaner.Cleaned made = cleaned(file, "a WebP with EXIF and XMP");
        check(made.whole && Arrays.equals(made.bytes, webpFile(extended(0x20), icc, image)),
                "keeps the profile and the picture, clears both flags and the size fits");

        for (boolean prefixed : new boolean[] {false, true}) {
            byte[] turned = cleaned(webpFile(extended(0x08), image,
                    prefixed ? riff("EXIF", "Exif\0\0", exif(false, 6)) : riff("EXIF", exif(false, 6))), "a turned WebP").bytes;
            byte[] ours = {'M', 'M', 0, 42, 0, 0, 0, 8, 0, 1, 1, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0};
            check(Arrays.equals(turned, webpFile(extended(0x08), image, riff("EXIF", ours))),
                    "keeps the orientation and its flag");
        }
        check(Arrays.equals(cleaned(webpFile(image, riff("EXIF", exif(true, 6))), "EXIF without the extended header").bytes,
                webpFile(image)), "was never read, so it goes");

        byte[] animated = webpFile(extended(0x10 | 0x02 | 0x04), anim, dirty, frame, riff("XMP ", SECRET));
        check(Arrays.equals(cleaned(animated, "an animated WebP").bytes, webpFile(extended(0x10 | 0x02), anim, frame, frame)),
                "every frame stays, and nothing else inside a frame");
        byte[] plain = webpFile(extended(0x10), alpha, riff("VP8 ", "frame"));
        check(cleaned(plain, "a WebP with transparency").bytes == plain, "needs no change");

        refused(join("RIFF", le(900, 4), "WEBP", image), "a size beyond the file");
        refused(webpFile(extended(0)), "no picture");
        refused(webpFile(join("VP8L", le(900, 4), "x")), "a chunk beyond the file");
        refused(webpFile(join("VP8L", le(0xffffffffL, 4), "x")), "a chunk length near the top");
        refused(webpFile(join("VP8L", le(3, 4), "abc")), "a missing padding byte");
        refused(webpFile(image, extended(0)), "the extended header out of place");
        refused(webpFile(extended(0x02), anim, riff("ANMF", new byte[16], riff("XMP ", "x"))), "a frame with no picture");
        refused(webpFile(extended(0x02), anim, riff("ANMF", new byte[4])), "a short frame");
        refused(webpFile(extended(0x08), image, riff("EXIF", "nonsense")), "EXIF that cannot be read");
    }

    // ---- MP4 and QuickTime ----------------------------------------------------------------------

    private static byte[] box(String name, Object... payload) {
        byte[] data = join(payload);
        return join(be(data.length + 8, 4), name, data);
    }

    private static byte[] wide(String name, Object... payload) {
        byte[] data = join(payload);
        return join(be(1, 4), name, be(data.length + 16, 8), data);
    }

    private static byte[] hdlr(String handler) { return box("hdlr", be(0, 4), be(0, 4), handler, new byte[12], 0); }

    private static byte[] trak(String handler, long offset, byte[]... extra) {
        return box("trak", box("tkhd", new byte[20]),
                box("mdia", box("mdhd", new byte[24]), hdlr(handler),
                        box("minf", box("vmhd", new byte[12]),
                                box("stbl", box("stsd", new byte[8]), box("stco", be(0, 4), be(1, 4), be(offset, 4))))),
                join((Object[]) extra));
    }

    private static final byte[] FTYP = box("ftyp", "mp42", be(0, 4), "isom", "mp42");
    private static final String PLACE = "+59.9139+010.7522/ " + SECRET;

    /** ftyp, mdat, moov: the media box comes first, so the offsets do not depend on the moov. */
    private static byte[] movieFile(byte[]... inMoov) {
        return join(FTYP, box("mdat", "samples!"), box("moov", box("mvhd", new byte[20]), join((Object[]) inMoov)));
    }

    private static final long SAMPLE = FTYP.length + 8;

    private static void unchangedShape(byte[] before, byte[] after, String what) {
        check(after.length == before.length, what + ": no offset moves");
        check(find(after, "samples!".getBytes()) == find(before, "samples!".getBytes()), what + ": media stays put");
    }

    /** Writes where the samples really are into the file's one offset table. */
    private static void pointAtSamples(byte[] file) {
        System.arraycopy(be(find(file, "samples!".getBytes()), 4), 0, file, find(file, "stco".getBytes()) + 12, 4);
    }

    private static void movie() {
        byte[] userData = box("udta", box("\u00a9xyz", be(PLACE.length(), 2), be(0x15c7, 2), PLACE),
                box("loci", be(0, 4), PLACE), box("\u00a9mak", "Maker " + SECRET), be(0, 4));
        byte[] keys = box("meta", be(0, 4), hdlr("mdta"),
                box("keys", be(0, 4), be(1, 4), box("mdta", "com.apple.quicktime.location.ISO6709")),
                box("ilst", box("\0\0\0\u0001", box("data", be(1, 4), be(0, 4), PLACE))));
        byte[] file = movieFile(userData, keys, box("Xtra", SECRET), box("uuid", new byte[16], SECRET),
                trak("vide", SAMPLE, box("udta", SECRET), box("meta", SECRET)), trak("soun", SAMPLE));
        MediaCleaner.Cleaned made = cleaned(file, "location in udta and in meta keys");
        check(made.whole, "a picture and a sound track leave nothing to warn about");
        unchangedShape(file, made.bytes, "a movie");
        check(!has(made.bytes, "udta") && !has(made.bytes, "meta") && !has(made.bytes, "Xtra") && has(made.bytes, "free"),
                "those boxes are free space now");
        check(has(made.bytes, "vide") && has(made.bytes, "soun") && has(made.bytes, "stco"), "the tracks are as they were");

        byte[] placed = join(FTYP, box("uuid", new byte[16], "<xmp>" + SECRET), box("meta", SECRET),
                box("udta", SECRET), box("free", SECRET), box("skip", SECRET), box("sefd", SECRET),
                box("mdat", "samples!"), box("wide"),
                box("moov", box("mvhd", new byte[20]), box("free", SECRET), trak("vide", 0)));
        pointAtSamples(placed);
        MediaCleaner.Cleaned swept = cleaned(placed, "entries beside the movie box");
        unchangedShape(placed, swept.bytes, "entries at the top");
        check(swept.whole && !has(swept.bytes, "uuid") && !has(swept.bytes, "udta") && !has(swept.bytes, "sefd"),
                "are free space now");

        byte[] large = join(FTYP, wide("mdat", "samples!"),
                wide("moov", box("mvhd", new byte[20]), wide("udta", PLACE), trak("vide", FTYP.length + 16)));
        MediaCleaner.Cleaned big = cleaned(large, "64-bit box sizes");
        check(big.bytes.length == large.length && has(big.bytes, "free") && find(big.bytes, be(1, 4)) >= 0,
                "keep their size fields");

        byte[] toEnd = join(FTYP, box("moov", box("mvhd", new byte[20]), box("udta", PLACE), trak("vide", 0)),
                be(0, 4), "mdat", "samples!");
        pointAtSamples(toEnd);
        unchangedShape(toEnd, cleaned(toEnd, "a media box that runs to the end").bytes, "open-ended mdat");

        for (String handler : new String[] {"meta", "text", "sbtl", "camm"}) {
            byte[] timed = movieFile(box("udta", PLACE), trak("vide", SAMPLE), trak(handler, SAMPLE));
            MediaCleaner.Cleaned partly = cleaned(timed, "a " + handler + " track");
            check(!partly.whole, "a " + handler + " track can hold a place, so the warning stays");
        }
        check(cleaned(movieFile(trak("vide", SAMPLE), trak("tmcd", SAMPLE)), "a time code track").whole, "is no place");

        byte[] spherical = {(byte) 0xff, (byte) 0xcc, (byte) 0x82, 0x63, (byte) 0xf8, 0x55, 0x4a, (byte) 0x93,
                (byte) 0x88, 0x14, 0x58, 0x7a, 0x02, 0x52, 0x1f, (byte) 0xdd};
        byte[] sphere = movieFile(trak("vide", SAMPLE, box("uuid", spherical, "<rdf/>")));
        check(cleaned(sphere, "a spherical video").bytes == sphere, "keeps the box that lays the picture out");

        byte[] fragmented = join(FTYP, box("moov", box("mvhd", new byte[20]), box("mvex", box("trex", new byte[24]),
                        box("udta", SECRET)), box("trak", box("mdia", hdlr("vide")))),
                box("moof", box("mfhd", new byte[8]), box("traf", box("tfhd", new byte[8]), box("udta", SECRET))),
                box("mdat", "samples!"));
        unchangedShape(fragmented, cleaned(fragmented, "a fragmented file").bytes, "fragments");

        byte[] quick = join(box("ftyp", "qt  ", be(0, 4), "qt  "), box("wide"), box("mdat", "samples!"),
                box("moov", box("mvhd", new byte[20]), box("udta", PLACE), trak("vide", 36)));
        cleaned(quick, "a QuickTime file");
        byte[] audio = join(box("ftyp", "M4A ", be(0, 4)), box("mdat", "samples!"),
                box("moov", box("udta", PLACE), trak("soun", 24)));
        cleaned(audio, "an audio file in the same container");
    }

    private static void movieRefused() {
        byte[] good = movieFile(trak("vide", SAMPLE));
        check(MediaCleaner.parse(good) != null, "the base file is good");
        refused(join(good, new byte[3]), "bytes after the last box");
        refused(join(good, be(4, 4), "free"), "a box smaller than its header");
        refused(join(good, be(900, 4), "free"), "a box beyond the file");
        refused(join(good, be(1, 4), "free", be(-1, 8)), "a 64-bit size beyond the file");
        refused(join(good, be(1, 4), "free", be(1L << 32 | 16, 8)), "a 64-bit size whose low half looks right");
        refused(join(good, be(1, 4), "free"), "a 64-bit size that is cut off");
        refused(movieFile(box("cmov", "x")), "a compressed movie");
        refused(movieFile(trak("vide", SAMPLE), box("rmra", "x")), "a reference movie");
        refused(movieFile(trak("vide", 2)), "a sample offset outside the media box");
        refused(movieFile(box("trak", box("mdia", box("mdhd", new byte[24])))), "a track with no handler");
        refused(movieFile(), "no tracks");
        refused(join(FTYP, box("mdat", "x")), "no movie box");
        refused(join(FTYP, box("moov", box("mvhd", new byte[20]), trak("vide", 0))), "no media box");
        refused(join(good, box("moov", box("mvhd", new byte[20]))), "two movie boxes");
        refused(movieFile(box("trak", box("mdia", hdlr("vide"), box("minf", box("stbl",
                box("stco", be(0, 4), be(1000000, 4))))))), "more offsets than fit");
        refused(movieFile(box("trak", box("mdia", box("hdlr", be(0, 4))))), "a handler that is too short");
        refused(movieFile(box("udta", PLACE), be(0, 4), box("free")), "a size of zero inside a box");
        for (String brand : new String[] {"heic", "mif1", "avif", "zzzz"}) {
            refused(join(box("ftyp", brand, be(0, 4), "isom"), Arrays.copyOfRange(good, FTYP.length, good.length)),
                    "the " + brand + " brand");
        }
        refused(join(box("ftyp", "isom", be(0, 4), "heic"), Arrays.copyOfRange(good, FTYP.length, good.length)),
                "a picture brand listed as compatible");
        refused(Arrays.copyOfRange(good, FTYP.length, good.length), "a file without a brand box");
    }

    private static void otherTypes() {
        refused(join("GIF89a", new byte[20]), "a GIF");
        refused("%PDF-1.7 ".getBytes(), "a PDF");
        refused(new byte[0], "nothing");
        refused(new byte[] {1}, "one byte");
        check("image/gif".equals(MediaCleaner.imageType(join("GIF89a", 0)))
                && "image/jpeg".equals(MediaCleaner.imageType(jpeg()))
                && "image/png".equals(MediaCleaner.imageType(png()))
                && "image/webp".equals(MediaCleaner.imageType(webpFile(riff("VP8 ", "x"))))
                && MediaCleaner.imageType(FTYP) == null && MediaCleaner.imageType(new byte[2]) == null,
                "the picture types by their first bytes");
    }

    /** Files made of very many tiny parts are turned down instead of followed. */
    private static void manyParts() {
        ByteArrayOutputStream comments = new ByteArrayOutputStream(), boxes = new ByteArrayOutputStream();
        byte[] comment = segment(0xfe, "x"), table = segment(0xdd, 0, 1), free = box("free");
        for (int i = 0; i <= MediaCleaner.MAX_PARTS; i++) {
            comments.write(comment, 0, comment.length);
            comments.write(table, 0, table.length);
            boxes.write(free, 0, free.length);
        }
        refused(jpeg(comments.toByteArray()), "ten thousand left-out segments between kept ones");
        refused(join(movieFile(trak("vide", SAMPLE)), boxes.toByteArray()), "ten thousand boxes");
        ByteArrayOutputStream pieces = new ByteArrayOutputStream();
        for (int i = 0; i <= MediaCleaner.MAX_PARTS; i++) pieces.write(table, 0, table.length);
        check(MediaCleaner.parse(jpeg(pieces.toByteArray())) != null, "kept neighbours are one part");
        // Two media boxes: an offset may point into either.
        byte[] two = join(FTYP, box("mdat", "samples!"), box("mdat", "more"),
                box("moov", box("mvhd", new byte[20]), trak("vide", SAMPLE + 16), trak("soun", SAMPLE)));
        check(MediaCleaner.parse(two) != null, "offsets in the first and the second media box");
        refused(join(FTYP, box("mdat", "samples!"), box("mdat", "more"),
                box("moov", box("mvhd", new byte[20]), trak("vide", SAMPLE + 8))), "an offset on a box header");
    }

    /** Every cut and a great many changed bytes: never an exception, never a result that does not parse. */
    private static void damaged() {
        java.util.List<byte[]> samples = new java.util.ArrayList<>();
        samples.add(jpeg(segment(0xe1, "Exif\0\0", exif(true, 6)), segment(0xe2, "ICC_PROFILE\0", 1, 1, "p")));
        samples.add(jpeg(segment(0xe1, "Exif\0\0", exif(false, 3))));
        samples.add(png(chunk("eXIf", exif(true, 6)), chunk("tEXt", "a\0b")));
        samples.add(webpFile(extended(0x0a), riff("ANIM", new byte[6]),
                riff("ANMF", new byte[16], riff("VP8 ", "x")), riff("EXIF", exif(true, 6))));
        samples.add(movieFile(box("udta", PLACE), box("meta", SECRET), trak("vide", SAMPLE)));
        Random random = new Random(31);
        for (byte[] sample : samples) {
            check(MediaCleaner.parse(sample) != null, "the sample is good");
            for (int length = 0; length < sample.length; length++) {
                MediaCleaner.Cleaned cut = MediaCleaner.parse(Arrays.copyOf(sample, length));
                check(cut == null || length > sample.length - 2, "a cut file is not cleaned: " + length);
            }
            for (int round = 0; round < 20000; round++) {
                byte[] bad = sample.clone();
                for (int changes = 1 + random.nextInt(4); changes > 0; changes--) {
                    int at = random.nextInt(bad.length);
                    bad[at] = random.nextBoolean() ? (byte) random.nextInt(256) : random.nextBoolean() ? (byte) 0xff : 0;
                }
                MediaCleaner.Cleaned made = MediaCleaner.parse(bad);
                if (made != null && MediaCleaner.parse(made.bytes) == null)
                    throw new AssertionError("an output that does not parse, round " + round);
            }
            check(true, "20000 changed copies");
        }
    }
}
