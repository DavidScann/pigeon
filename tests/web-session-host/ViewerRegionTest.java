package org.messengpui.nativeapp;

import java.util.ArrayDeque;
import java.util.Arrays;
import java.util.Random;

/**
 * The sharper zoom's rules: when a region of the file is needed, which one and how coarsely, where its pixels
 * go under each EXIF orientation, which files are left alone, and that a late region is dropped.
 */
public final class ViewerRegionTest {
    private static int checks;
    private static void check(boolean value, String what) {
        if (!value) throw new AssertionError(what);
        ++checks;
    }

    private static boolean near(float a, float b) { return Math.abs(a - b) < 0.01f; }

    // ---- when, which and how coarse --------------------------------------------------------------

    private static final int VIEW_W = 1080, VIEW_H = 2400;

    /** A 4000 by 3000 file decoded 1000 wide, on the viewer's zoom. */
    private static ViewerRegion.Plan at(ViewerMath.Zoom zoom) {
        return ViewerRegion.plan(VIEW_W, VIEW_H, zoom.left(), zoom.top(), 1000 * zoom.drawScale(),
                750 * zoom.drawScale(), 1000, 4000, 3000);
    }

    private static ViewerMath.Zoom zoomed(float factor) {
        ViewerMath.Zoom zoom = new ViewerMath.Zoom();
        zoom.size(VIEW_W, VIEW_H, 1000, 750);
        zoom.pinch(factor, VIEW_W / 2f, VIEW_H / 2f);
        return zoom;
    }

    private static long pixels(ViewerRegion.Plan plan) {
        return (long) Math.ceil((plan.right - plan.left) / (double) plan.sample)
                * (long) Math.ceil((plan.bottom - plan.top) / (double) plan.sample);
    }

    private static void needed() {
        // Fitted, this file is shown 1080 wide from 1000 decoded pixels: barely past them.
        check(ViewerRegion.plan(VIEW_W, VIEW_H, 0, 795, 1000, 750, 1000, 4000, 3000) == null, "not enlarged");
        check(ViewerRegion.plan(VIEW_W, VIEW_H, 0, 795, 1050, 788, 1000, 4000, 3000) == null, "a hair over is not");
        check(at(zoomed(1.5f)) != null, "enlarged, and the file has more");
        check(ViewerRegion.plan(VIEW_W, VIEW_H, -500, 0, 3000, 2250, 1000, 1000, 750) == null,
                "the file has no more");
        check(ViewerRegion.plan(VIEW_W, VIEW_H, -500, 0, 3000, 2250, 1000, 1150, 862) == null,
                "or too little more to be worth it");
        check(ViewerRegion.plan(VIEW_W, VIEW_H, 2000, 0, 3000, 2250, 1000, 4000, 3000) == null, "nothing on screen");
        check(ViewerRegion.plan(0, 0, 0, 0, 3000, 2250, 1000, 4000, 3000) == null, "no view yet");

        // Zoom 4: 4320 wide on screen, so one file pixel is more than a screen pixel.
        ViewerRegion.Plan deep = at(zoomed(4));
        check(deep.sample == 1, "every pixel of the file");
        check(deep.seenLeft <= 1500 && deep.seenRight >= 2500 && deep.seenTop <= 389 && deep.seenBottom >= 2611
                && deep.seenLeft >= 1499 && deep.seenRight <= 2501, "what is on screen");
        check(deep.left < deep.seenLeft && deep.right > deep.seenRight && deep.top < deep.seenTop
                && deep.bottom > deep.seenBottom, "with room around it");
        check(deep.seenLeft - deep.left <= 0.13f * VIEW_W / 1.08f + 1, "but not much");
        check(pixels(deep) <= VIEW_W * VIEW_H * ViewerRegion.BUDGET, "about a screen of pixels");

        // Zoom 2.5: the visible part at full size would be far more than a screen.
        ViewerRegion.Plan shallow = at(zoomed(2.5f));
        check(shallow.sample == 2 && pixels(shallow) <= VIEW_W * VIEW_H * ViewerRegion.BUDGET, "coarser");

        // A file much larger than the screen needs no more than the screen can show.
        ViewerRegion.Plan huge = ViewerRegion.plan(VIEW_W, VIEW_H, -540, 0, 2160, 2400, 500, 9500, 10556);
        check(huge.sample == 4, "the largest sample that still fills the screen");
        ViewerRegion.Plan vast = ViewerRegion.plan(VIEW_W, VIEW_H, -540, 0, 2160, 2400, 500, 16000, 17778);
        check(vast.sample == 8 && pixels(vast) <= VIEW_W * VIEW_H * ViewerRegion.BUDGET,
                "or coarser, where that would be several screens of pixels");

        // A wide strip must not ask for a bitmap side nothing can draw.
        ViewerRegion.Plan strip = ViewerRegion.plan(2400, 1080, -2000, 500, 8000, 80, 1600, 30000, 300);
        check(strip != null && (strip.right - strip.left) / strip.sample <= ViewerRegion.MAX_SIDE, "side limit");

        Random random = new Random(7);
        int planned = 0;
        for (int i = 0; i < 5000; i++) {
            int width = 800 + random.nextInt(12000), height = 800 + random.nextInt(12000);
            int base = Math.max(1, width / (1 + random.nextInt(8)));
            float shownW = base * (1 + random.nextFloat() * 6), shownH = shownW * height / width;
            float left = -random.nextFloat() * Math.max(0, shownW - VIEW_W);
            float top = -random.nextFloat() * Math.max(0, shownH - VIEW_H);
            ViewerRegion.Plan plan = ViewerRegion.plan(VIEW_W, VIEW_H, left, top, shownW, shownH, base, width, height);
            if (plan == null) continue;
            planned++;
            boolean sound = plan.sample >= 1 && Integer.bitCount(plan.sample) == 1
                    && plan.left >= 0 && plan.top >= 0 && plan.right <= width && plan.bottom <= height
                    && plan.left <= plan.seenLeft && plan.top <= plan.seenTop
                    && plan.right >= plan.seenRight && plan.bottom >= plan.seenBottom
                    && plan.right > plan.left && plan.bottom > plan.top
                    && pixels(plan) <= VIEW_W * VIEW_H * ViewerRegion.BUDGET * 1.01
                    && (float) width / plan.sample >= base * ViewerRegion.FINER;
            if (!sound) throw new AssertionError("unsound plan at case " + i);
        }
        check(planned > 1000, "the cases above did plan");
    }

    private static void covering() {
        ViewerMath.Zoom zoom = zoomed(4);
        ViewerRegion.Plan held = at(zoom);
        check(held.covers(held), "itself");
        zoom.pan(60, -60);
        check(held.covers(at(zoom)), "a short pan needs no new decode");
        zoom.pan(600, 0);
        check(!held.covers(at(zoom)), "a long one does");
        zoom.pan(-1200, 0);
        check(!held.covers(at(zoom)), "either way");

        int[] file = {0, 0, 4000, 3000}, middle = {1000, 1000, 2000, 2000};
        ViewerRegion.Plan coarse = new ViewerRegion.Plan(2, file, middle);
        ViewerRegion.Plan fine = new ViewerRegion.Plan(1, file, middle);
        check(fine.covers(coarse) && !coarse.covers(fine), "a coarser one is not sharp enough");
    }

    // ---- orientation -----------------------------------------------------------------------------

    private static int[][] mirrored(int[][] grid) {
        int height = grid.length, width = grid[0].length;
        int[][] out = new int[height][width];
        for (int y = 0; y < height; y++) for (int x = 0; x < width; x++) out[y][x] = grid[y][width - 1 - x];
        return out;
    }

    /** A quarter turn clockwise. */
    private static int[][] turned(int[][] grid) {
        int height = grid.length, width = grid[0].length;
        int[][] out = new int[width][height];
        for (int y = 0; y < width; y++) for (int x = 0; x < height; x++) out[y][x] = grid[height - 1 - x][y];
        return out;
    }

    /** What EXIF asks a viewer to do with the stored pixels, built from mirroring and quarter turns. */
    private static int[][] upright(int[][] stored, int orientation) {
        switch (orientation) {
            case 2: return mirrored(stored);
            case 3: return turned(turned(stored));
            case 4: return mirrored(turned(turned(stored)));
            case 5: return mirrored(turned(stored));
            case 6: return turned(stored);
            case 7: return mirrored(turned(turned(turned(stored))));
            case 8: return turned(turned(turned(stored)));
            default: return stored;
        }
    }

    private static void orientations() {
        int width = 7, height = 5;
        int[][] stored = new int[height][width];
        for (int y = 0; y < height; y++) for (int x = 0; x < width; x++) stored[y][x] = y * width + x;
        for (int o = 1; o <= 8; o++) {
            int[][] shown = upright(stored, o);
            int w = shown[0].length, h = shown.length;
            check(ViewerRegion.turned(o) == (w == height), "which lie on their side: " + o);
            boolean points = true, rects = true, placed = true;
            for (int y = 0; y < height; y++) for (int x = 0; x < width; x++) {
                float[] at = ViewerRegion.upright(o, x + 0.5f, y + 0.5f, width, height);
                points &= shown[(int) at[1]][(int) at[0]] == stored[y][x];
            }
            check(points, "stored pixels show where EXIF says: " + o);
            for (int l = 0; l < w; l++) for (int t = 0; t < h; t++)
                for (int r = l + 1; r <= w; r++) for (int b = t + 1; b <= h; b++) {
                    int[] part = ViewerRegion.stored(o, new int[] {l, t, r, b}, width, height);
                    // The stored rectangle, turned the same way, is the upright one asked for.
                    int[][] cut = new int[part[3] - part[1]][part[2] - part[0]];
                    for (int y = 0; y < cut.length; y++) for (int x = 0; x < cut[0].length; x++)
                        cut[y][x] = stored[part[1] + y][part[0] + x];
                    int[][] got = upright(cut, o);
                    rects &= got.length == b - t && got[0].length == r - l;
                    if (rects) for (int y = t; y < b; y++) for (int x = l; x < r; x++)
                        rects &= got[y - t][x - l] == shown[y][x];
                }
            check(rects, "every rectangle: " + o);

            // A bitmap decoded from a stored part at half size lands on its upright place.
            int[] part = {2, 1, 6, 5};
            float contentW = w * 10, contentH = h * 20;
            float[] m = ViewerRegion.place(o, part, width, height, 2, 2, contentW, contentH);
            for (int u = 0; u <= 2; u++) for (int v = 0; v <= 2; v++) {
                float[] want = ViewerRegion.upright(o, 2 + u * 2, 1 + v * 2, width, height);
                placed &= near(m[0] * u + m[1] * v + m[2], want[0] * 10)
                        && near(m[3] * u + m[4] * v + m[5], want[1] * 20);
            }
            check(placed && m[6] == 0 && m[7] == 0 && m[8] == 1, "drawn over the same place: " + o);
        }
        check(ViewerRegion.sameShape(3000, 4000, 750, 1000) && ViewerRegion.sameShape(4001, 3000, 1001, 750),
                "the base has the file's shape, give or take rounding");
        check(!ViewerRegion.sameShape(4000, 3000, 750, 1000), "a base that was turned and a file that was not");
    }

    // ---- which files -----------------------------------------------------------------------------

    private static byte[] bytes(String text) {
        byte[] out = new byte[text.length()];
        for (int i = 0; i < out.length; i++) out[i] = (byte) text.charAt(i);
        return out;
    }

    private static final String PNG = "\u0089PNG\r\n\032\n";

    private static String chunk(String type, int size) {
        return "\0\0\0" + (char) size + type + "x".repeat(size) + "CRC!";
    }

    private static String riff(String type, int size) {
        return type + (char) size + "\0\0\0" + "x".repeat(size + size % 2);
    }

    private static String box(String brands) {
        return "\0\0\0" + (char) (8 + brands.length()) + "ftyp" + brands;
    }

    private static void files() {
        byte[] jpeg = bytes("\u00ff\u00d8\u00ff\u00e0rest");
        byte[] png = bytes(PNG + chunk("IHDR", 13) + chunk("IDAT", 3));
        byte[] pngExif = bytes(PNG + chunk("IHDR", 13) + chunk("eXIf", 5) + chunk("IDAT", 3));
        byte[] pngExifLate = bytes(PNG + chunk("IHDR", 13) + chunk("IDAT", 3) + chunk("eXIf", 5) + chunk("IEND", 0));
        byte[] pngMoving = bytes(PNG + chunk("IHDR", 13) + chunk("acTL", 8) + chunk("eXIf", 5) + chunk("IDAT", 3));
        byte[] webp = bytes("RIFF\0\0\0\0WEBP" + riff("VP8 ", 5));
        byte[] webpExif = bytes("RIFF\0\0\0\0WEBP" + riff("VP8 ", 5) + riff("EXIF", 4));
        byte[] webpMoving = bytes("RIFF\0\0\0\0WEBP" + riff("VP8X", 10) + riff("ANIM", 6));
        byte[] webpMovingExif = bytes("RIFF\0\0\0\0WEBP" + riff("VP8X", 10) + riff("ANIM", 6) + riff("EXIF", 4));
        byte[] heic = bytes(box("heic\0\0\0\0mif1heic"));
        byte[] heif = bytes(box("mif1\0\0\0\0mif1miaf"));
        check(ViewerRegion.format(jpeg) == ViewerRegion.JPEG && ViewerRegion.format(png) == ViewerRegion.PNG
                && ViewerRegion.format(webp) == ViewerRegion.WEBP, "the three read a part at a time");
        check(ViewerRegion.format(heic) == ViewerRegion.HEIF && ViewerRegion.format(heif) == ViewerRegion.HEIF,
                "a HEIC and a plain HEIF");
        for (String other : new String[] {"GIF89a......", "BM......", "",
                box("avif\0\0\0\0mif1avif"), box("mif1\0\0\0\0mif1avif"), box("avis\0\0\0\0avis"),
                box("heic\0\0\0\0msf1heic"), box("hevc\0\0\0\0hevc"), box("isom\0\0\0\0isommp42"),
                "\0\0\0\u0018ftyp"}) {
            check(ViewerRegion.format(bytes(other)) == ViewerRegion.OTHER, "not a still HEIF or the others");
            for (int sdk : new int[] {26, 28, 34})
                check(ViewerRegion.orientation(sdk, bytes(other), 1) == 0, "others are left alone");
        }
        for (int o = 1; o <= 8; o++) {
            check(ViewerRegion.orientation(28, jpeg, o) == o, "a JPEG turns as the base did");
            check(ViewerRegion.orientation(27, jpeg, o) == o, "below 28 too");
        }
        check(ViewerRegion.orientation(34, jpeg, 0) == 1 && ViewerRegion.orientation(34, jpeg, 9) == 1,
                "no such orientation is none");
        for (int sdk : new int[] {26, 27, 28, 29, 30, 34})
            check(ViewerRegion.orientation(sdk, png, 0) == 1 && ViewerRegion.orientation(sdk, webp, 0) == 1, "plain");
        check(!ViewerRegion.asks(34, jpeg) && !ViewerRegion.asks(34, png) && !ViewerRegion.asks(34, webp),
                "nothing to ask of a JPEG, or of a plain PNG or WebP");
        check(ViewerRegion.orientation(27, pngExif, 0) == 1, "which the old base never read");
        check(ViewerRegion.orientation(26, heic, 6) == 0 && ViewerRegion.orientation(27, heic, 1) == 0
                && !ViewerRegion.asks(27, heic), "a HEIF is no one's before API 28");

        // From API 28 a HEIF is read, from 30 a PNG or WebP with EXIF data. Between, they are left alone.
        for (byte[] file : new byte[][] {pngExif, pngExifLate, webpExif}) {
            check(!ViewerRegion.asks(28, file) && !ViewerRegion.asks(29, file) && ViewerRegion.asks(30, file),
                    "ExifInterface reads them from API 30");
            for (int o = 0; o <= 9; o++) {
                int want = o >= 1 && o <= 8 ? o : 0;
                check(ViewerRegion.orientation(28, file, o) == 0 && ViewerRegion.orientation(29, file, o) == 0,
                        "not read for sure at 28 and 29");
                check(ViewerRegion.orientation(30, file, o) == want && ViewerRegion.orientation(34, file, o) == want,
                        "shown as ExifInterface says: " + o);
            }
        }
        for (int sdk : new int[] {28, 34}) {
            check(ViewerRegion.asks(sdk, heic) && ViewerRegion.asks(sdk, heif), "a HEIF always asks");
            for (byte[] file : new byte[][] {heic, heif}) for (int o = 0; o <= 9; o++) {
                // Only a rotation is a HEIF's own; a mirror, or no answer, is left alone.
                boolean turn = o == 1 || o == 3 || o == 6 || o == 8;
                check(ViewerRegion.orientation(sdk, file, o) == (turn ? o : 0), "a HEIF turns by rotation: " + o);
            }
        }
        // Animated stays as it is, with EXIF data or without.
        check(!ViewerRegion.asks(34, webpMoving) && !ViewerRegion.asks(34, webpMovingExif)
                && !ViewerRegion.asks(34, pngMoving), "nothing to ask of an animation");
        for (byte[] file : new byte[][] {webpMoving, webpMovingExif, pngMoving})
            for (int o = 0; o <= 8; o++) check(ViewerRegion.orientation(34, file, o) == 0, "an animation too");
        check(ViewerRegion.orientation(28, webpMoving, 1) == 0, "from API 28");
        check(ViewerRegion.orientation(27, webpMoving, 1) == 1, "below it the base is its first frame, as it was");
        check(ViewerRegion.orientation(34, bytes(PNG + "\u00ff\u00ff\u00ff\u00ffIDAT"), 1) == 1,
                "a broken length ends the walk");
    }

    // ---- late regions ----------------------------------------------------------------------------

    private static int alive;

    private static final class Bits implements MediaLoad.Resource {
        boolean recycled;
        Bits() { ++alive; }
        public void release() {
            if (!recycled) --alive;
            recycled = true;
        }
    }

    private static void stale() {
        ArrayDeque<Runnable> worker = new ArrayDeque<>(), main = new ArrayDeque<>();
        MediaLoad<Bits> tiles = new MediaLoad<>(worker::add, main::add);
        int[] shown = {0};
        tiles.show(wanted -> new Bits(), tile -> shown[0]++);
        worker.poll().run();
        main.poll().run();
        Bits first = tiles.held();
        check(shown[0] == 1 && alive == 1, "held");

        // A finger comes down: what is held stays, what is on its way does not.
        tiles.cancel();
        check(tiles.held() == first && !first.recycled, "cancel keeps the one on screen");

        tiles.show(wanted -> new Bits(), tile -> shown[0]++);
        check(first.recycled && alive == 0, "let go before the next is decoded");
        worker.poll().run();
        check(alive == 1, "decoded, not yet handed over");
        tiles.cancel();
        check(alive == 0, "recycled when the view moved on");
        main.poll().run();
        check(shown[0] == 1 && tiles.held() == null, "and never drawn");

        // Cancelled while it was still queued: not even decoded.
        boolean[] ran = {false};
        tiles.show(wanted -> { ran[0] = true; return new Bits(); }, tile -> shown[0]++);
        tiles.cancel();
        worker.poll().run();
        check(!ran[0] && alive == 0 && main.isEmpty(), "a replaced request does nothing");

        // Cancelled mid-decode.
        tiles.show(wanted -> { tiles.cancel(); return new Bits(); }, tile -> shown[0]++);
        worker.poll().run();
        check(alive == 0 && main.isEmpty() && shown[0] == 1, "recycled where it landed");

        tiles.show(wanted -> new Bits(), tile -> shown[0]++);
        worker.poll().run();
        tiles.close();
        check(alive == 0, "closing recycles");
        main.poll().run();
        check(shown[0] == 1, "nothing after close");
    }

    public static void main(String[] args) {
        needed();
        covering();
        orientations();
        files();
        stale();
        System.out.println("ViewerRegionTest: " + checks + " checks passed");
    }
}
