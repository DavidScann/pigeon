package org.messengpui.nativeapp;

import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.zip.CRC32;

/**
 * Takes location and camera data out of a JPEG, PNG, WebP, MP4 or QuickTime file without decoding it. No Android
 * types.
 *
 * <p>The file is untrusted. Every length is checked against the bytes that are there, every step moves forward,
 * and anything unexpected means the file is not cleaned. JPEG, PNG and WebP are written again with only the parts
 * that change how the picture looks. MP4 and QuickTime are changed in place, so that no offset moves.
 */
final class MediaCleaner {
    static final class Cleaned {
        /** The file to send: the input itself when nothing had to change. */
        final byte[] bytes;
        /** False when the file has a place that is not cleaned here, so the warning stays. */
        final boolean whole;

        private Cleaned(byte[] bytes, boolean whole) {
            this.bytes = bytes;
            this.whole = whole;
        }
    }

    /**
     * The most ranges of a picture, or boxes side by side in a movie, that are followed. Real files have far
     * fewer. A file made of millions of tiny parts is not cleaned, so that it cannot use up the memory.
     */
    static final int MAX_PARTS = 10_000;

    private MediaCleaner() {}

    /** The file without those entries, or null when it cannot be parsed for certain. {@code file} is not changed. */
    static Cleaned clean(byte[] file) {
        try { return parse(file); }
        catch (RuntimeException unexpected) { return null; }
    }

    /** {@link #clean} without its last guard, so that a test sees a bounds mistake. */
    static Cleaned parse(byte[] d) {
        if (d.length > AttachmentInput.LIMIT) return null;
        String type = imageType(d);
        if ("image/jpeg".equals(type)) return jpeg(d, true);
        if ("image/png".equals(type)) return png(d);
        if ("image/webp".equals(type)) return webp(d);
        if (d.length >= 12 && is(d, 4, "ftyp")) return movie(d);
        return null;
    }

    /**
     * A JPEG with its picture and nothing else: no colour profile either, for one that was decoded into sRGB.
     * Null when it cannot be parsed for certain.
     */
    static Cleaned bare(byte[] jpeg) {
        if (jpeg.length > AttachmentInput.LIMIT || !"image/jpeg".equals(imageType(jpeg))) return null;
        try { return jpeg(jpeg, false); }
        catch (RuntimeException unexpected) { return null; }
    }

    /** The picture type the first bytes name, or null. This says nothing about the rest of the file. */
    static String imageType(byte[] d) {
        if (d.length >= 3 && d[0] == (byte) 0xff && d[1] == (byte) 0xd8 && d[2] == (byte) 0xff) return "image/jpeg";
        if (d.length >= 8 && d[0] == (byte) 0x89 && is(d, 1, "PNG\r\n\u001a\n")) return "image/png";
        if (d.length >= 12 && is(d, 0, "RIFF") && is(d, 8, "WEBP")) return "image/webp";
        if (d.length >= 6 && (is(d, 0, "GIF87a") || is(d, 0, "GIF89a"))) return "image/gif";
        return null;
    }

    // ---- the output of the picture formats: ranges of the input and a few bytes of our own ----------

    private static final class Pieces {
        private final byte[] source;
        private final List<byte[]> own = new ArrayList<>();
        /** From and length in the source, or -1 and the index of bytes of our own. */
        private final List<int[]> parts = new ArrayList<>();
        int size;

        Pieces(byte[] source) { this.source = source; }

        void keep(int from, int length) {
            if (length == 0) return;
            size += length;
            // Neighbouring ranges are one, so only what is left out makes a new part.
            int[] last = parts.isEmpty() ? null : parts.get(parts.size() - 1);
            if (last != null && last[0] >= 0 && last[0] + last[1] == from) last[1] += length;
            else parts.add(new int[] {from, length});
        }

        void add(byte[] bytes) {
            parts.add(new int[] {-1, own.size()});
            own.add(bytes);
            size += bytes.length;
        }

        Cleaned done() {
            if (size > AttachmentInput.LIMIT || parts.size() > MAX_PARTS) return null;
            byte[] made = new byte[size];
            int at = 0;
            for (int[] part : parts) {
                byte[] from = part[0] < 0 ? own.get(part[1]) : source;
                int start = part[0] < 0 ? 0 : part[0], length = part[0] < 0 ? from.length : part[1];
                System.arraycopy(from, start, made, at, length);
                at += length;
            }
            if (!Arrays.equals(made, source)) return new Cleaned(made, true);
            Arrays.fill(made, (byte) 0);
            return new Cleaned(source, true);
        }
    }

    // ---- JPEG -----------------------------------------------------------------------------------

    /**
     * Keeps the frame and scans, the JFIF header without its thumbnail, the colour profile, the Adobe colour
     * transform and the orientation. Every other application segment, every comment and whatever follows the end
     * of the picture is left out, which includes the further pictures of a multi-picture or motion photo.
     */
    private static Cleaned jpeg(byte[] d, boolean profile) {
        Pieces out = new Pieces(d);
        out.keep(0, 2);
        int at = 2;
        boolean frame = false, scan = false, exif = false;
        while (true) {
            if (d.length - at < 2 || d[at] != (byte) 0xff) return null;
            int marker = d[at + 1] & 255;
            if (marker == 0xff) { at++; continue; } // A fill byte.
            if (marker == 0xd9) {
                if (!scan) return null;
                out.keep(at, 2);
                return out.done();
            }
            boolean table = marker >= 0xc0 && marker <= 0xcf || marker >= 0xda && marker <= 0xdf;
            boolean extra = marker >= 0xe0 && marker <= 0xef || marker == 0xfe;
            if (!table && !extra || d.length - at < 4) return null;
            int length = u16(d, at + 2);
            if (length < 2 || length > d.length - at - 2) return null;
            int data = at + 4, n = length - 2, end = at + 2 + length;
            if (marker == 0xe0) {
                if (n >= 14 && is(d, data, "JFIF\0")) {
                    out.add(new byte[] {(byte) 0xff, (byte) 0xe0, 0, 16});
                    out.keep(data, 12);
                    out.add(new byte[] {0, 0}); // No thumbnail.
                }
            } else if (marker == 0xe1) {
                if (!exif && n >= 6 && is(d, data, "Exif\0\0")) {
                    exif = true;
                    int turn = orientation(d, data + 6, n - 6);
                    if (turn < 0) return null;
                    if (turn > 1) {
                        out.add(new byte[] {(byte) 0xff, (byte) 0xe1, 0, 34, 'E', 'x', 'i', 'f', 0, 0});
                        out.add(tiff(turn));
                    }
                }
            } else if (marker == 0xe2) {
                if (profile && n >= 12 && is(d, data, "ICC_PROFILE\0")) out.keep(at, end - at);
            } else if (marker == 0xee) {
                if (n >= 12 && is(d, data, "Adobe")) {
                    out.add(new byte[] {(byte) 0xff, (byte) 0xee, 0, 14});
                    out.keep(data, 12);
                }
            } else if (table) {
                out.keep(at, end - at);
                if (marker <= 0xcf && marker != 0xc4 && marker != 0xc8 && marker != 0xcc) frame = true;
                if (marker == 0xda) {
                    if (!frame) return null;
                    scan = true;
                    // The coded picture runs to the next marker that is neither a stuffed byte nor a restart.
                    int next = end;
                    while (d.length - next >= 2) {
                        if (d[next] != (byte) 0xff) { next++; continue; }
                        int code = d[next + 1] & 255;
                        if (code == 0 || code >= 0xd0 && code <= 0xd7) next += 2;
                        else if (code == 0xff) next++;
                        else break;
                    }
                    if (d.length - next < 2) return null;
                    out.keep(end, next - end);
                    end = next;
                }
            }
            at = end;
        }
    }

    // ---- Orientation ----------------------------------------------------------------------------

    /** The orientation in the first directory of a TIFF block: 1 when it names none, -1 when it cannot be read. */
    static int orientation(byte[] d, int at, int n) {
        if (n < 8) return -1;
        boolean little = d[at] == 'I' && d[at + 1] == 'I';
        if (!little && !(d[at] == 'M' && d[at + 1] == 'M') || number(d, at + 2, 2, little) != 42) return -1;
        long directory = number(d, at + 4, 4, little);
        if (directory < 8 || directory > n - 2) return -1;
        int entry = at + (int) directory;
        long entries = number(d, entry, 2, little);
        if (entries * 12 > n - directory - 2) return -1;
        for (entry += 2; entries > 0; entries--, entry += 12) {
            if (number(d, entry, 2, little) != 0x112) continue;
            long type = number(d, entry + 2, 2, little);
            if (type != 3 && type != 4 || number(d, entry + 4, 4, little) != 1) return -1;
            long value = number(d, entry + 8, type == 3 ? 2 : 4, little);
            // Viewers show a value outside this range as it is stored.
            return value >= 1 && value <= 8 ? (int) value : 1;
        }
        return 1;
    }

    /** How a JPEG asks to be turned, 1 to 8. 1 when it does not say, or is no JPEG. Reads no further than its header. */
    static int turn(byte[] d) {
        if (!"image/jpeg".equals(imageType(d))) return 1;
        int at = 2;
        while (d.length - at >= 4 && d[at] == (byte) 0xff) {
            int marker = d[at + 1] & 255;
            if (marker == 0xff) { at++; continue; }
            int length = u16(d, at + 2);
            // The scan ends the header.
            if (marker == 0xda || marker == 0xd9 || length < 2 || length > d.length - at - 2) return 1;
            if (marker == 0xe1 && length >= 8 && is(d, at + 4, "Exif\0\0"))
                return Math.max(1, orientation(d, at + 10, length - 8));
            at += 2 + length;
        }
        return 1;
    }

    /** A TIFF block that holds the orientation and nothing else. */
    private static byte[] tiff(int turn) {
        return new byte[] {'M', 'M', 0, 42, 0, 0, 0, 8, 0, 1, 1, 0x12, 0, 3, 0, 0, 0, 1, 0, (byte) turn, 0, 0,
                0, 0, 0, 0};
    }

    // ---- PNG ------------------------------------------------------------------------------------

    /** Chunks that change how the picture, or its animation, looks. */
    private static final String PNG_KEPT =
            " IHDR PLTE IDAT IEND tRNS cHRM gAMA iCCP sBIT sRGB cICP mDCV mDCv cLLI cLLi bKGD pHYs acTL fcTL fdAT ";

    private static Cleaned png(byte[] d) {
        Pieces out = new Pieces(d);
        out.keep(0, 8);
        int at = 8;
        boolean header = false, picture = false, exif = false;
        while (true) {
            if (d.length - at < 12) return null;
            long length = number(d, at, 4, false);
            if (length > d.length - at - 12) return null;
            int n = (int) length, end = at + 12 + n;
            for (int i = at + 4; i < at + 8; i++) {
                if (!(d[i] >= 'A' && d[i] <= 'Z' || d[i] >= 'a' && d[i] <= 'z')) return null;
            }
            CRC32 crc = new CRC32();
            crc.update(d, at + 4, n + 4);
            if (crc.getValue() != number(d, end - 4, 4, false)) return null;
            String name = new String(d, at + 4, 4, StandardCharsets.ISO_8859_1);
            if (name.equals("IHDR") == header || !header && n != 13) return null;
            header = true;
            if (name.equals("IEND")) {
                if (!picture || n != 0) return null;
                out.keep(at, 12);
                return out.done();
            }
            picture |= name.equals("IDAT");
            if (name.equals("eXIf")) {
                if (!exif) {
                    exif = true;
                    int turn = orientation(d, at + 8, n);
                    if (turn < 0) return null;
                    if (turn > 1) out.add(pngChunk("eXIf", tiff(turn)));
                }
            } else if (PNG_KEPT.contains(" " + name + " ")) out.keep(at, end - at);
            // A chunk that a decoder must understand, and we do not.
            else if ((d[at + 4] & 0x20) == 0) return null;
            at = end;
        }
    }

    private static byte[] pngChunk(String name, byte[] data) {
        byte[] chunk = new byte[data.length + 12];
        put(chunk, 0, data.length, false);
        for (int i = 0; i < 4; i++) chunk[4 + i] = (byte) name.charAt(i);
        System.arraycopy(data, 0, chunk, 8, data.length);
        CRC32 crc = new CRC32();
        crc.update(chunk, 4, data.length + 4);
        put(chunk, data.length + 8, crc.getValue(), false);
        return chunk;
    }

    // ---- WebP -----------------------------------------------------------------------------------

    private static final int WEBP_EXIF = 8, WEBP_XMP = 4;

    private static Cleaned webp(byte[] d) {
        long riff = number(d, 4, 4, true);
        if (riff < 4 || riff > d.length - 8) return null;
        int end = 8 + (int) riff, at = 12, turn = 1;
        byte[] start = new byte[12], extended = null;
        System.arraycopy(d, 0, start, 0, 12);
        Pieces out = new Pieces(d);
        out.add(start);
        boolean picture = false, exif = false;
        while (at < end) {
            if (end - at < 8) return null;
            long length = number(d, at + 4, 4, true);
            if (length > end - at - 8 || length + (length & 1) > end - at - 8) return null;
            int n = (int) length, data = at + 8, next = data + n + (n & 1);
            if (is(d, at, "VP8X")) {
                if (at != 12 || n != 10) return null;
                extended = Arrays.copyOfRange(d, at, next);
                out.add(extended);
            } else if (is(d, at, "ICCP") || is(d, at, "ANIM") || is(d, at, "ALPH")) {
                out.keep(at, next - at);
            } else if (is(d, at, "VP8 ") || is(d, at, "VP8L")) {
                picture = true;
                out.keep(at, next - at);
            } else if (is(d, at, "ANMF")) {
                if (!webpFrame(d, at, n, out)) return null;
                picture = true;
            } else if (is(d, at, "EXIF") && !exif) {
                exif = true;
                int skip = n >= 6 && is(d, data, "Exif\0\0") ? 6 : 0;
                turn = orientation(d, data + skip, n - skip);
                if (turn < 0) return null;
            }
            // XMP and chunks of other names are left out. A reader must ignore the ones it does not know.
            at = next;
        }
        if (!picture) return null;
        if (extended != null) {
            extended[8] &= ~(WEBP_EXIF | WEBP_XMP);
            // A file without the extended header has no flags, and its EXIF chunk is not read.
            if (turn > 1) {
                extended[8] |= WEBP_EXIF;
                byte[] chunk = new byte[34];
                System.arraycopy("EXIF".getBytes(StandardCharsets.US_ASCII), 0, chunk, 0, 4);
                put(chunk, 4, 26, true);
                System.arraycopy(tiff(turn), 0, chunk, 8, 26);
                out.add(chunk);
            }
        }
        put(start, 4, out.size - 8, true);
        return out.done();
    }

    /** One animation frame: its header, its picture and transparency, and nothing else. */
    private static boolean webpFrame(byte[] d, int frame, int n, Pieces out) {
        if (n < 16) return false;
        int at = frame + 24, end = frame + 8 + n;
        List<int[]> kept = new ArrayList<>();
        int size = 16;
        boolean picture = false;
        while (at < end) {
            if (end - at < 8) return false;
            long length = number(d, at + 4, 4, true);
            if (length > end - at - 8 || length + (length & 1) > end - at - 8) return false;
            int next = at + 8 + (int) (length + (length & 1));
            boolean image = is(d, at, "VP8 ") || is(d, at, "VP8L");
            if (image || is(d, at, "ALPH")) {
                picture |= image;
                kept.add(new int[] {at, next - at});
                size += next - at;
            }
            at = next;
        }
        if (!picture) return false;
        byte[] header = {'A', 'N', 'M', 'F', 0, 0, 0, 0};
        put(header, 4, size, true);
        out.add(header);
        out.keep(frame + 8, 16);
        for (int[] part : kept) out.keep(part[0], part[1]);
        return true;
    }

    // ---- MP4 and QuickTime ----------------------------------------------------------------------

    private static final class Box {
        final int at, size;
        /** The bytes of length and name, then of the body. A uuid box's own name is part of the body. */
        final int head;
        final String name;

        Box(int at, int size, int head, String name) {
            this.at = at; this.size = size; this.head = head; this.name = name;
        }

        int body() { return at + head; }
        int end() { return at + size; }
    }

    /** The boxes between two offsets, or null. A size of zero, "to the end", is allowed at the top only. */
    private static List<Box> boxes(ByteBuffer d, int at, int end, boolean top) {
        List<Box> found = new ArrayList<>();
        while (at < end) {
            if (end - at < 8) return null;
            long size = number(d, at, 4, false);
            int head = 8;
            if (size == 1) {
                if (end - at < 16) return null;
                head = 16;
                if (number(d, at + 8, 4, false) != 0) return null;
                size = number(d, at + 12, 4, false);
            } else if (size == 0) {
                if (!top) return null;
                size = end - at;
            }
            if (size < head || size > end - at || found.size() == MAX_PARTS) return null;
            found.add(new Box(at, (int) size, head, ascii(d, at + 4)));
            at += (int) size;
        }
        return found;
    }

    /** Files of these brands are pictures in the same container. Their entries are elsewhere. */
    private static final String PICTURE_BRANDS = " heic heix heim heis hevc hevx hevm hevs mif1 mif2 msf1 avif avis crx  ";
    private static final String MOVIE_BRANDS =
            " isom iso2 iso3 iso4 iso5 iso6 iso7 iso8 iso9 mp41 mp42 mp71 avc1 M4V  M4A  M4B  M4VH M4VP qt   dash mmp4 MSNV XAVC NDAS f4v  F4V  ";
    /** The one box of its kind that changes the picture: how a spherical video is laid out. */
    private static final byte[] SPHERICAL = {(byte) 0xff, (byte) 0xcc, (byte) 0x82, 0x63, (byte) 0xf8, 0x55, 0x4a,
            (byte) 0x93, (byte) 0x88, 0x14, 0x58, 0x7a, 0x02, 0x52, 0x1f, (byte) 0xdd};

    private static final class Movie {
        final ByteBuffer d;
        final List<Box> blank = new ArrayList<>();
        final List<Box> media = new ArrayList<>();
        boolean whole = true, tracks;

        Movie(ByteBuffer d) { this.d = d; }

        /**
         * Blanks what {@code this} marked, in {@code out}, which holds the same file. A box keeps its place and
         * size under the name of free space, and its body is zeroed. True when any byte changed.
         */
        boolean blank(ByteBuffer out) {
            boolean changed = false;
            byte[] free = {'f', 'r', 'e', 'e'};
            for (Box box : blank) {
                if (!box.name.equals("skip")) {
                    for (int i = 0; i < 4; i++) {
                        changed |= out.get(box.at + 4 + i) != free[i];
                        out.put(box.at + 4 + i, free[i]);
                    }
                }
                for (int at = box.body(); at < box.end(); at++) {
                    if (out.get(at) != 0) {
                        changed = true;
                        out.put(at, (byte) 0);
                    }
                }
            }
            return changed;
        }

        /**
         * The boxes inside {@code parent} that are known to be needed to play. Every other one, with the location,
         * maker and descriptive entries among them, is marked to be blanked. Null when the boxes do not add up.
         */
        List<Box> needed(Box parent, String names) {
            List<Box> all = boxes(d, parent.body(), parent.end(), false);
            if (all == null) return null;
            List<Box> kept = new ArrayList<>();
            for (Box box : all) {
                // A movie that is compressed or that points at other files cannot be read here.
                if (box.name.equals("cmov") || box.name.equals("rmra")) return null;
                if (names.contains(" " + box.name + " ") || spherical(box)) kept.add(box);
                else blank.add(box);
            }
            return kept;
        }

        private boolean spherical(Box box) {
            if (!box.name.equals("uuid") || box.size - box.head < 16) return false;
            for (int i = 0; i < 16; i++) if (d.get(box.body() + i) != SPHERICAL[i]) return false;
            return true;
        }

        boolean movie(Box moov) {
            List<Box> inside = needed(moov, " mvhd trak mvex iods pssh ");
            if (inside == null) return false;
            for (Box box : inside) {
                if (box.name.equals("trak") && !track(box)) return false;
                if (box.name.equals("mvex") && needed(box, " mehd trex leva ") == null) return false;
            }
            return tracks;
        }

        private boolean track(Box trak) {
            List<Box> inside = needed(trak, " tkhd edts mdia tref tapt clip matt load txas trgr ");
            if (inside == null) return false;
            boolean media = false;
            for (Box mdia : inside) {
                if (!mdia.name.equals("mdia")) continue;
                List<Box> parts = needed(mdia, " mdhd hdlr minf elng ");
                if (parts == null) return false;
                for (Box part : parts) {
                    if (part.name.equals("hdlr")) {
                        if (part.size - part.head < 12) return false;
                        String handler = ascii(d, part.body() + 8);
                        media = true;
                        if (handler.equals("vide") || handler.equals("soun")) tracks = true;
                        // A track of samples that are neither: a place can be written into those, over time.
                        else if (!handler.equals("tmcd")) whole = false;
                    } else if (part.name.equals("minf") && !table(part)) return false;
                }
            }
            return media;
        }

        private boolean table(Box minf) {
            List<Box> inside = needed(minf, " vmhd smhd hmhd nmhd sthd gmhd dinf stbl hdlr ");
            if (inside == null) return false;
            for (Box stbl : inside) {
                if (!stbl.name.equals("stbl")) continue;
                List<Box> tables = boxes(d, stbl.body(), stbl.end(), false);
                if (tables == null) return false;
                for (Box box : tables) {
                    boolean wide = box.name.equals("co64");
                    if (!wide && !box.name.equals("stco")) continue;
                    if (box.size - box.head < 8) return false;
                    long count = number(d, box.body() + 4, 4, false);
                    int each = wide ? 8 : 4;
                    if (count > (box.size - box.head - 8) / each) return false;
                    for (int i = 0; i < count; i++) {
                        int at = box.body() + 8 + i * each;
                        if (wide && number(d, at, 4, false) != 0) return false;
                        // Every sample must be in a media box, so that nothing blanked here is one.
                        if (!sample(number(d, wide ? at + 4 : at, 4, false))) return false;
                    }
                }
            }
            return true;
        }

        /** Whether an offset is inside a media box. They are listed in the order of the file. */
        private boolean sample(long at) {
            int low = 0, high = media.size() - 1;
            while (low <= high) {
                int middle = (low + high) >>> 1;
                Box box = media.get(middle);
                if (at < box.body()) high = middle - 1;
                else if (at >= box.end()) low = middle + 1;
                else return true;
            }
            return false;
        }

        boolean fragment(Box moof) {
            List<Box> inside = needed(moof, " mfhd traf pssh ");
            if (inside == null) return false;
            for (Box box : inside) {
                if (box.name.equals("traf")
                        && needed(box, " tfhd tfdt trun sbgp sgpd saiz saio senc subs ") == null) return false;
            }
            return true;
        }
    }

    private static Cleaned movie(byte[] d) {
        Movie movie = plan(ByteBuffer.wrap(d));
        if (movie == null) return null;
        byte[] made = d.clone();
        if (movie.blank(ByteBuffer.wrap(made))) return new Cleaned(made, movie.whole);
        Arrays.fill(made, (byte) 0);
        return new Cleaned(d, movie.whole);
    }

    /**
     * {@link #clean} of an MP4 or QuickTime file too large to copy, changed where it is, such as a mapped file.
     * Null when it is no such file or cannot be parsed for certain, and then nothing was changed; else whether
     * nothing is left to warn about.
     */
    static Boolean cleanMovie(ByteBuffer file) {
        try {
            if (file.limit() < 12 || !is(file, 4, "ftyp")) return null;
            Movie movie = plan(file);
            if (movie == null) return null;
            movie.blank(file);
            return movie.whole;
        } catch (RuntimeException unexpected) { return null; }
    }

    /**
     * For a movie this app wrote itself: {@link #cleanMovie}, and the dates it was written on are zeroed too.
     * False unless nothing was left to warn about, and then the file is not to be used.
     */
    static boolean cleanMade(ByteBuffer file) {
        try {
            if (!Boolean.TRUE.equals(cleanMovie(file))) return false;
            return undate(file, 0, file.limit(), 0);
        } catch (RuntimeException unexpected) { return false; }
    }

    /** Zeroes the creation and modification times of the movie, track and media headers. */
    private static boolean undate(ByteBuffer d, int at, int end, int depth) {
        List<Box> found = boxes(d, at, end, depth == 0);
        if (found == null) return false;
        for (Box box : found) {
            if (box.name.equals("moov") || box.name.equals("trak") || box.name.equals("mdia")) {
                if (depth > 2 || !undate(d, box.body(), box.end(), depth + 1)) return false;
            } else if (box.name.equals("mvhd") || box.name.equals("tkhd") || box.name.equals("mdhd")) {
                // Version and flags, then two times of four bytes, or of eight in version 1.
                if (box.size - box.head < 4) return false;
                int times = d.get(box.body()) == 1 ? 16 : 8;
                if (box.size - box.head < 4 + times) return false;
                for (int i = 4; i < 4 + times; i++) d.put(box.body() + i, (byte) 0);
            }
        }
        return true;
    }

    /** What has to be blanked, or null. Changes nothing. */
    private static Movie plan(ByteBuffer d) {
        List<Box> top = boxes(d, 0, d.limit(), true);
        if (top == null || top.isEmpty()) return null;
        Box brands = top.get(0);
        if (!brands.name.equals("ftyp") || brands.size - brands.head < 8 || (brands.size - brands.head) % 4 != 0)
            return null;
        for (int at = brands.body(); at < brands.end(); at += 4) {
            if (at == brands.body() + 4) continue; // The version of the major brand, not a brand.
            String brand = ascii(d, at);
            if (PICTURE_BRANDS.contains(" " + brand + " ")) return null;
            if (at == brands.body() && !MOVIE_BRANDS.contains(" " + brand + " ") && !brand.startsWith("3g")) return null;
        }
        Movie movie = new Movie(d);
        Box moov = null;
        for (Box box : top) {
            if (box.name.equals("mdat")) movie.media.add(box);
            else if (box.name.equals("moov")) {
                if (moov != null) return null;
                moov = box;
            } else if (box != brands && !" moof mfra sidx styp ssix pdin wide ".contains(" " + box.name + " ")) {
                movie.blank.add(box);
            }
        }
        if (moov == null || movie.media.isEmpty() || !movie.movie(moov)) return null;
        for (Box box : top) if (box.name.equals("moof") && !movie.fragment(box)) return null;
        return movie;
    }

    // ---- bytes ----------------------------------------------------------------------------------

    private static boolean is(byte[] d, int at, String word) {
        if (d.length - at < word.length()) return false;
        for (int i = 0; i < word.length(); i++) if (d[at + i] != (byte) word.charAt(i)) return false;
        return true;
    }

    private static boolean is(ByteBuffer d, int at, String word) {
        if (d.limit() - at < word.length()) return false;
        for (int i = 0; i < word.length(); i++) if (d.get(at + i) != (byte) word.charAt(i)) return false;
        return true;
    }

    private static long number(ByteBuffer d, int at, int count, boolean little) {
        long value = 0;
        for (int i = 0; i < count; i++) value = value << 8 | d.get(at + (little ? count - 1 - i : i)) & 255;
        return value;
    }

    /** Four bytes as the name they are. */
    private static String ascii(ByteBuffer d, int at) {
        char[] name = new char[4];
        for (int i = 0; i < 4; i++) name[i] = (char) (d.get(at + i) & 255);
        return new String(name);
    }

    private static int u16(byte[] d, int at) { return (d[at] & 255) << 8 | d[at + 1] & 255; }

    private static long number(byte[] d, int at, int count, boolean little) {
        long value = 0;
        for (int i = 0; i < count; i++) value = value << 8 | d[at + (little ? count - 1 - i : i)] & 255;
        return value;
    }

    private static void put(byte[] d, int at, long value, boolean little) {
        for (int i = 0; i < 4; i++) d[at + (little ? i : 3 - i)] = (byte) (value >>> 8 * i);
    }
}
