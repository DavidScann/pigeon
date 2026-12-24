package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** The steps of a photo edit, the way between screen and picture, the eight orientations and the draft. */
public final class PhotoEditTest {
    private static int checks;

    private static void check(boolean condition, String message) {
        checks++;
        if (!condition) throw new AssertionError(message);
    }

    private static void near(float actual, float expected, String message) {
        check(Math.abs(actual - expected) < 0.01f, message + ": " + actual + " not " + expected);
    }

    private static void near(float[] actual, float[] expected, String message) {
        check(actual.length == expected.length, message + ": length");
        for (int i = 0; i < actual.length; i++) near(actual[i], expected[i], message + " [" + i + "]");
    }

    private static float[] apply(float[] m, float x, float y) {
        return new float[] {m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]};
    }

    public static void main(String[] args) {
        orientations();
        turnsAndCuts();
        matrices();
        undo();
        changed();
        marks();
        words();
        frames();
        bounds();
        files();
        draft();
        photoQuality();
        System.out.println("PhotoEditTest: " + checks + " assertions passed");
    }

    private static NativeSendFlow.File photo(String mime, byte[] data, boolean sticker, int width, int height) {
        return new NativeSendFlow.File("photo", mime, data, sticker, width, height, new byte[] {11});
    }

    private static void photoQuality() {
        byte[] jpeg = {(byte) 255, (byte) 216, (byte) 255, 1};
        NativeSendFlow.File original = photo("image/jpeg", jpeg, false, 4000, 3000);
        check(PhotoQuality.offered(original), "a high resolution JPEG");
        check(!PhotoQuality.offered(photo("image/jpeg", jpeg, false, 2048, 200)), "already fits");
        check(!PhotoQuality.offered(photo("image/jpeg", jpeg, false, 33000, 100)), "oversized");
        check(!PhotoQuality.offered(photo("image/jpeg", jpeg, true, 2100, 100)), "a sticker");
        check(!PhotoQuality.offered(photo("image/webp", jpeg, false, 4096, 200)), "incorrect file type");
        check(!PhotoQuality.offered(photo("image/gif", "GIF89a".getBytes(), false, 4096, 200)), "a GIF");
        byte[] webp = "RIFF0000WEBPVP8X00000".getBytes();
        webp[20] = 2;
        check(!PhotoQuality.offered(photo("image/webp", webp, false, 4096, 200)), "animated WebP");
        byte[] png = {(byte)137,80,78,71,13,10,26,10,0,0,0,0,97,99,84,76};
        check(!PhotoQuality.offered(photo("image/png", png, false, 4096, 200)), "animated PNG");
        check(Arrays.equals(PhotoQuality.fit(3600, 2400), new int[]{2048,1365}), "landscape fits");
        check(Arrays.equals(PhotoQuality.fit(3000, 4000), new int[]{1536,2048}), "portrait fits");
        check(Arrays.equals(PhotoQuality.fit(400, 300), new int[]{400,300}), "no enlargement");
        check(Arrays.equals(PhotoQuality.fit(32768, 1), new int[]{2048,1}), "a panorama keeps a row");
        for (int width : new int[] {2049, 4000, 5000, 12000, 32768}) {
            for (int height : new int[] {1, 3000, 8000, 32768}) {
                int sample = PhotoQuality.sample(width, height);
                long pixels = ((width + sample - 1L) / sample) * ((height + sample - 1L) / sample);
                check(pixels <= PhotoEdit.MAX_PIXELS && Integer.bitCount(sample) == 1, "bounded decode");
            }
        }
        PhotoQuality choice = new PhotoQuality(original);
        check(choice.selected() == original && !choice.busy(), "keeps prepared file by default");
        check(choice.choose(false) && choice.busy() && choice.selected() == null, "no fallback while preparing");
        check(!choice.choose(true) && choice.selected() == original && !choice.busy(), "switch back immediately");
        check(!choice.choose(false) && choice.busy(), "only one conversion");
        choice.prepared(null);
        check(!choice.busy() && choice.selected() == null, "a failure cannot send the larger file");
        check(choice.choose(false), "an explicit retry");
        NativeSendFlow.File smaller = photo("image/jpeg", jpeg.clone(), false, 2048, 1536);
        choice.prepared(smaller);
        check(choice.selected() == smaller && choice.selected().withCaption("text").bytes == smaller.bytes,
                "caption on the right file");
        check(!choice.choose(true) && !choice.choose(false) && choice.selected() == smaller, "reuse the copy");
        choice.close();
        check(choice.selected() == null && !choice.choose(false), "closed");
        check(Arrays.equals(smaller.bytes, new byte[4]) && smaller.thumbnail[0] == 0
                && original.bytes[0] != 0 && original.thumbnail[0] != 0, "only own buffers released");
        choice = new PhotoQuality(original);
        choice.choose(false);
        choice.close();
        NativeSendFlow.File late = photo("image/jpeg", jpeg.clone(), false, 2048, 1536);
        choice.prepared(late);
        check(late.bytes[0] == 0 && late.thumbnail[0] == 0 && choice.selected() == null, "late copy wiped");
    }

    /**
     * What EXIF says each value means: which side of the shown picture the stored first row is, and which
     * side the stored first column is.
     */
    private static final String[][] SIDES = {{"top", "left"}, {"top", "right"}, {"bottom", "right"},
            {"bottom", "left"}, {"left", "top"}, {"right", "top"}, {"right", "bottom"}, {"left", "bottom"}};

    private static void orientations() {
        int w = 400, h = 300;
        for (int exif = 1; exif <= 8; exif++) {
            float[] m = PhotoEdit.upright(exif, w, h);
            boolean sideways = exif >= 5;
            check(ViewerRegion.turned(exif) == sideways, "sideways " + exif);
            float shownW = sideways ? h : w, shownH = sideways ? w : h;
            // The middle of the stored first row and first column.
            float[] row = apply(m, w / 2f, 0), column = apply(m, 0, h / 2f);
            near(row, middle(SIDES[exif - 1][0], shownW, shownH), "first row, " + exif);
            near(column, middle(SIDES[exif - 1][1], shownW, shownH), "first column, " + exif);
            // Nothing lands outside, so nothing is cut off.
            for (float[] corner : new float[][] {{0, 0}, {w, 0}, {0, h}, {w, h}}) {
                float[] at = apply(m, corner[0], corner[1]);
                check((at[0] == 0 || at[0] == shownW) && (at[1] == 0 || at[1] == shownH), "corner " + exif);
            }
        }
        near(PhotoEdit.upright(0, w, h), PhotoEdit.upright(1, w, h), "no value is as stored");
    }

    private static float[] middle(String side, float w, float h) {
        switch (side) {
            case "top": return new float[] {w / 2, 0};
            case "bottom": return new float[] {w / 2, h};
            case "left": return new float[] {0, h / 2};
            default: return new float[] {w, h / 2};
        }
    }

    private static void turnsAndCuts() {
        PhotoEdit edit = new PhotoEdit(400, 300);
        near(edit.aspect(), 4f / 3, "as opened");
        edit.turn();
        check(edit.turns() == 1, "one turn");
        near(edit.aspect(), 3f / 4, "a turn swaps the shape");
        near(edit.source(0, 0), new float[] {0, 1}, "top left after a turn right is the old bottom left");
        near(edit.source(1, 0), new float[] {0, 0}, "top right after a turn right is the old top left");
        // Cut the left half of what is seen: the old bottom half.
        check(edit.cut(0, 0, 0.5f, 1), "cut after turn");
        near(area(edit), new float[] {0, 0.5f, 1, 1}, "left of a turned picture is its old bottom");

        PhotoEdit other = new PhotoEdit(400, 300);
        check(other.cut(0, 0, 0.5f, 1), "cut first");
        other.turn();
        near(area(other), new float[] {0, 0, 0.5f, 1}, "cut then turn keeps the old left");
        check(!Arrays.equals(area(edit), area(other)), "order matters");

        for (int turns = 0; turns < 4; turns++) {
            PhotoEdit all = new PhotoEdit(400, 300);
            all.cut(0.1f, 0.2f, 0.9f, 0.7f);
            for (int i = 0; i < turns; i++) all.turn();
            all.cut(0.25f, 0.1f, 0.95f, 0.8f);
            for (float[] point : new float[][] {{0, 0}, {1, 0}, {0.3f, 0.6f}, {0.5f, 0.5f}}) {
                float[] there = all.source(point[0], point[1]);
                near(all.view(there[0], there[1]), point, "there and back, " + turns);
                check(there[0] >= 0.099f && there[0] <= 0.901f && there[1] >= 0.199f && there[1] <= 0.701f,
                        "a second cut stays inside the first, " + turns);
            }
        }
    }

    private static float[] area(PhotoEdit edit) {
        PhotoEdit.Area area = edit.area();
        return new float[] {area.left, area.top, area.right, area.bottom};
    }

    /** The drawing matrix must agree with the point mapping, or the sent picture differs from the shown one. */
    private static void matrices() {
        int w = 800, h = 600;
        for (int turns = 0; turns < 4; turns++) {
            PhotoEdit edit = new PhotoEdit(w, h);
            for (int i = 0; i < turns; i++) edit.turn();
            edit.cut(0.2f, 0.1f, 0.7f, 0.9f);
            int[] out = edit.size(w, h);
            check(out[0] > 0 && out[1] > 0, "size");
            near((float) out[0] / out[1], edit.aspect(), "output has the shape shown, " + turns);
            float[] m = edit.matrix(w, h, out[0], out[1]);
            for (float[] point : new float[][] {{0, 0}, {1, 0}, {0, 1}, {1, 1}, {0.25f, 0.75f}}) {
                float[] there = edit.source(point[0], point[1]);
                near(apply(m, there[0] * w, there[1] * h), new float[] {point[0] * out[0], point[1] * out[1]},
                        "matrix, " + turns);
            }
            // The same steps on a small copy and on the whole picture show the same thing.
            float[] small = edit.matrix(w / 4, h / 4, out[0] / 4f, out[1] / 4f);
            near(apply(small, 0.4f * w / 4, 0.5f * h / 4), scale(apply(m, 0.4f * w, 0.5f * h), 0.25f), "any size");
        }
        PhotoEdit half = new PhotoEdit(4000, 3000);
        half.cut(0, 0, 0.5f, 0.5f);
        half.turn();
        check(Arrays.equals(half.size(4000, 3000), new int[] {1500, 2000}), "size of a cut and turned picture");
        float[] all = PhotoEdit.concat(half.matrix(4000, 3000, 1500, 2000), PhotoEdit.upright(6, 3000, 4000));
        // Stored sideways as a phone does: the shown top left is the stored bottom left.
        near(apply(all, 0, 4000), apply(half.matrix(4000, 3000, 1500, 2000), 0, 0), "orientation then steps");
    }

    private static float[] scale(float[] point, float by) { return new float[] {point[0] * by, point[1] * by}; }

    private static void undo() {
        PhotoEdit edit = new PhotoEdit(400, 300);
        check(!edit.undo(), "nothing to take back");
        edit.turn();
        edit.cut(0, 0, 0.5f, 1);
        edit.stroke(new float[] {0.1f, 0.1f, 0.2f, 0.2f}, 4, 1, PhotoEdit.WIDTHS[0]);
        edit.words("hello", 0.5f, 0.5f, 1, PhotoEdit.SIZES[0]);
        check(kinds(edit).equals("turn cut stroke text "), "order kept: " + kinds(edit));
        List<PhotoEdit.Step> before = edit.snapshot();
        check(edit.undo() && kinds(edit).equals("turn cut stroke "), "words taken back");
        check(edit.undo() && kinds(edit).equals("turn cut "), "line taken back");
        near(edit.area().bottom, 1, "cut still in force");
        check(edit.undo() && edit.turns() == 1 && edit.area().top == 0, "cut taken back");
        check(edit.undo() && edit.turns() == 0, "turn taken back");
        check(!edit.undo(), "empty again");
        edit.restore(before);
        check(edit.steps().size() == 4 && edit.turns() == 1, "restored");
    }

    private static String kinds(PhotoEdit edit) {
        String[] names = {"turn", "cut", "stroke", "text"};
        StringBuilder made = new StringBuilder();
        for (PhotoEdit.Step step : edit.steps()) made.append(names[step.kind]).append(' ');
        return made.toString();
    }

    private static void changed() {
        PhotoEdit edit = new PhotoEdit(400, 300);
        check(!edit.changed(), "untouched");
        for (int i = 0; i < 3; i++) edit.turn();
        check(edit.changed(), "three turns");
        edit.turn();
        check(!edit.changed(), "four turns are none");
        check(!edit.cut(0, 0, 1, 1), "a cut that keeps everything is no step");
        edit.cut(0.2f, 0, 1, 1);
        check(edit.changed(), "a cut");
        check(edit.uncut() && !edit.changed(), "the whole picture back is no change");
        check(!edit.uncut(), "nothing to put back");
        edit.words("a", 0.5f, 0.5f, 1, PhotoEdit.SIZES[0]);
        check(edit.changed(), "words");
        check(!edit.words("  \n ", 0.5f, 0.5f, 1, PhotoEdit.SIZES[0]), "no empty words");
        check(!edit.stroke(new float[2], 0, 1, PhotoEdit.WIDTHS[0]), "no empty line");
    }

    private static void marks() {
        PhotoEdit edit = new PhotoEdit(400, 200);
        edit.stroke(new float[] {0.25f, 0.5f, 2f, -1f}, 4, 0xff112233, PhotoEdit.WIDTHS[1]);
        PhotoEdit.Step line = edit.steps().get(0);
        near(line.points, new float[] {0.25f, 0.5f, 1, 0}, "points kept in picture fractions, held to the picture");
        near(line.size * 200, PhotoEdit.WIDTHS[1] * 200, "width by the shorter side");
        check(line.color == 0xff112233, "colour");

        // After a cut, the same pen is finer in picture terms, so it looks the same on screen.
        edit.cut(0, 0, 0.25f, 0.5f);
        edit.stroke(new float[] {0.5f, 0.5f}, 2, 1, PhotoEdit.WIDTHS[1]);
        near(edit.steps().get(2).size * 200, PhotoEdit.WIDTHS[1] * 100, "width follows what is seen");
        near(edit.steps().get(2).points, new float[] {0.125f, 0.25f}, "a point through the cut");

        // Words stand upright where they are put, and turn with the picture afterwards.
        PhotoEdit turned = new PhotoEdit(400, 200);
        turned.turn();
        turned.words("up", 0.25f, 0.5f, 1, PhotoEdit.SIZES[1]);
        PhotoEdit.Step words = turned.steps().get(1);
        check(words.turns == 1, "the turn in force is kept");
        near(new float[] {words.x, words.y}, new float[] {0.5f, 0.75f}, "put where the finger was");
        turned.turn();
        check(words.turns == 1 && turned.turns() == 2, "a later turn carries the words");
        near(turned.view(words.x, words.y), new float[] {0.5f, 0.25f}, "and moves them");
    }

    private static void words() {
        check(PhotoEdit.words("  two\r\nlines  ").equals("two\nlines"), "trimmed");
        check(PhotoEdit.words(null).equals(""), "none");
        String many = PhotoEdit.words("1\n2\n3\n4\n5\n6\n7\n8");
        check(many.split("\n").length == PhotoEdit.MAX_LINES, "line limit: " + many.split("\n").length);
        StringBuilder longest = new StringBuilder("a");
        for (int i = 0; i < PhotoEdit.MAX_WORDS; i++) longest.append("\ud83d\ude00");
        String kept = PhotoEdit.words(longest.toString());
        check(kept.length() <= PhotoEdit.MAX_WORDS, "length limit");
        check(!Character.isHighSurrogate(kept.charAt(kept.length() - 1)), "no half of a symbol");
    }

    private static void frames() {
        float[] frame = PhotoEdit.frame();
        near(PhotoEdit.edge(frame, PhotoEdit.LEFT, 0.05f), new float[] {0.05f, 0, 1, 1}, "left in");
        near(PhotoEdit.edge(frame, PhotoEdit.RIGHT, 0.05f), new float[] {0, 0, 0.95f, 1}, "right in");
        near(PhotoEdit.edge(frame, PhotoEdit.TOP, 0.05f), new float[] {0, 0.05f, 1, 1}, "top in");
        near(PhotoEdit.edge(frame, PhotoEdit.BOTTOM, 0.05f), new float[] {0, 0, 1, 0.95f}, "bottom in");
        near(PhotoEdit.edge(frame, PhotoEdit.LEFT, -0.05f), frame, "not past the picture");
        for (int side = 0; side < 4; side++) {
            float[] far = PhotoEdit.edge(frame, side, 5);
            check(far[2] - far[0] >= PhotoEdit.MIN_FRAME - 1e-4f && far[3] - far[1] >= PhotoEdit.MIN_FRAME - 1e-4f,
                    "something is left, " + side);
        }
        PhotoEdit edit = new PhotoEdit(400, 300);
        near(edit.shaped(1), new float[] {0.125f, 0, 0.875f, 1}, "square of a wide picture");
        near(edit.shaped(16f / 9), new float[] {0, 0.125f, 1, 0.875f}, "wider than the picture");
        edit.turn();
        near(edit.shaped(1), new float[] {0, 0.125f, 1, 0.875f}, "square of a turned picture");
        PhotoEdit cut = new PhotoEdit(400, 300);
        cut.cut(0, 0, 0.1f, 1);
        check(!cut.cut(0, 0, 0.1f, 1), "no cut thinner than the least");
    }

    private static void bounds() {
        check(PhotoEdit.sample(4032, 3024, PhotoEdit.MAX_PIXELS) == 1, "12 megapixels whole");
        check(PhotoEdit.sample(8160, 6144, PhotoEdit.MAX_PIXELS) == 2, "50 megapixels halved");
        check(PhotoEdit.sample(6000, 4000, PhotoEdit.MAX_PIXELS) == 2, "24 megapixels halved");
        for (int[] size : new int[][] {{32768, 32768}, {32767, 3}, {4097, 3072}, {1, 1}}) {
            int sample = PhotoEdit.sample(size[0], size[1], PhotoEdit.MAX_PIXELS);
            long pixels = (long) ((size[0] + sample - 1) / sample) * ((size[1] + sample - 1) / sample);
            check(pixels <= PhotoEdit.MAX_PIXELS, "within the bound: " + size[0]);
        }
        check(PhotoEdit.MAX_PIXELS * 4 == 48L * 1024 * 1024, "the stated bitmap size");
        check(new PhotoEdit(4032, 3024).scaled() == null, "no notice for a photo that fits");
        PhotoEdit large = new PhotoEdit(8160, 6144);
        check(Arrays.equals(large.scaled(), new int[] {4080, 3072}), "notice states what comes out");
        large.turn();
        check(Arrays.equals(large.scaled(), new int[] {3072, 4080}), "notice follows a turn");

        PhotoEdit full = new PhotoEdit(400, 300);
        for (int i = 0; i < PhotoEdit.MAX_STEPS; i++) check(full.turn(), "step " + i);
        check(!full.turn() && !full.words("x", 0, 0, 1, PhotoEdit.SIZES[0]), "no more than the bound");
        check(full.undo() && full.turn(), "room again after undo");
        float[] points = new float[2 * PhotoEdit.MAX_POINTS + 40];
        PhotoEdit line = new PhotoEdit(400, 300);
        line.stroke(points, points.length, 1, PhotoEdit.WIDTHS[0]);
        check(line.steps().get(0).points.length == 2 * PhotoEdit.MAX_POINTS, "points bounded");
    }

    private static byte[] png(String... chunks) {
        java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
        out.write(new byte[] {(byte) 0x89, 'P', 'N', 'G', 13, 10, 26, 10}, 0, 8);
        for (String name : chunks) {
            out.write(new byte[] {0, 0, 0, 0}, 0, 4);
            for (char c : name.toCharArray()) out.write(c);
            out.write(new byte[] {0, 0, 0, 0}, 0, 4);
        }
        return out.toByteArray();
    }

    private static void files() {
        byte[] webp = new byte[30];
        System.arraycopy("RIFF\0\0\0\0WEBPVP8X".getBytes(java.nio.charset.StandardCharsets.US_ASCII), 0, webp, 0, 16);
        check(PhotoEdit.editable("image/webp", webp), "still WebP");
        webp[20] = 2;
        check(!PhotoEdit.editable("image/webp", webp), "moving WebP");
        check(PhotoEdit.editable("image/jpeg", new byte[] {1}), "JPEG");
        check(PhotoEdit.editable("image/png", png("IHDR", "IDAT", "IEND")), "still PNG");
        check(!PhotoEdit.editable("image/png", png("IHDR", "acTL", "IDAT", "IEND")), "moving PNG");
        check(PhotoEdit.editable("image/png", png("IHDR", "IDAT", "acTL")), "a chunk after the data is not asked");
        for (String type : new String[] {"image/gif", "video/mp4", "application/pdf", "image/heic"})
            check(!PhotoEdit.editable(type, new byte[30]), type);
        check(PhotoEdit.type("image/jpeg", true).equals("image/jpeg"), "a JPEG stays one");
        check(PhotoEdit.type("image/png", true).equals("image/png"), "see-through stays PNG");
        check(PhotoEdit.type("image/png", false).equals("image/jpeg"), "a solid PNG is written as a photo");
        check(PhotoEdit.type("image/webp", true).equals("image/png"), "see-through WebP becomes PNG");
        check(PhotoEdit.name("IMG.webp", "image/jpeg").equals("IMG.jpg"), "name");
        check(PhotoEdit.name("a.b.PNG", "image/png").equals("a.b.png"), "name with dots");
        check(PhotoEdit.name("Attachment", "image/jpeg").equals("Attachment.jpg"), "name without ending");
    }

    private static void draft() {
        byte[] file = {1, 2, 3, 4};
        PhotoDraft draft = new PhotoDraft("thread", "name.jpg", "image/jpeg", true, file);
        byte[] copy = draft.copy();
        check(copy != file && Arrays.equals(copy, file), "unedited is the same bytes");
        check(!draft.changed() && !draft.unsaved(), "nothing yet");
        draft.edit = new PhotoEdit(400, 300);
        draft.enter();
        check(!draft.unsaved(), "opened");
        draft.edit.turn();
        check(draft.changed() && draft.unsaved(), "a turn is unsaved");
        draft.revert();
        check(!draft.changed() && !draft.unsaved(), "reverted");

        draft.edit.turn();
        draft.enter();
        check(!draft.unsaved() && draft.changed(), "edits from before are kept, not unsaved");
        draft.edit.undo();
        check(draft.unsaved(), "taking one back is a change");
        draft.revert();
        check(draft.changed() && draft.edit.turns() == 1, "back to what it was opened with");

        draft.frame = PhotoEdit.frame();
        check(!draft.unsaved(), "an untouched frame loses nothing");
        draft.frame = new float[] {0, 0, 0.5f, 1};
        check(draft.unsaved(), "a moved frame would be lost");
        draft.finish();
        check(draft.frame == null && draft.edit.steps().size() == 2, "Done applies the frame shown");

        draft.typing = "  ";
        check(!draft.unsaved() || draft.edit.steps().size() != 1, "blank words");
        draft.typing = null;
        draft.enter();
        draft.typing = "typed";
        check(draft.unsaved(), "typed words would be lost");
        draft.typing = null;
        draft.placing = "placed";
        draft.placeX = 0.25f;
        check(draft.unsaved(), "words being placed would be lost");
        draft.finish();
        check(draft.placing == null && draft.placeX == 0.5f && draft.edit.steps().size() == 3,
                "Done puts the words down");

        List<PhotoEdit.Step> held = new ArrayList<>(draft.edit.steps());
        draft.caption = "caption";
        draft.release();
        check(draft.released() && draft.copy() == null && draft.edit == null, "released");
        check(Arrays.equals(file, new byte[4]), "the picked file is wiped");
        check(draft.caption.isEmpty() && draft.typing == null && draft.placing == null, "words gone");
        check(!draft.changed() && !draft.unsaved() && held.size() == 3, "nothing left to send");
        draft.finish();
        draft.revert();
        draft.release();
    }
}
