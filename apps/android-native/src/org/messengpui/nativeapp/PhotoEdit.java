package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;

/**
 * What was done to a photo, as a list of steps. No Android types, so host tests can check undo, order,
 * orientation and the way from the screen back to the picture.
 *
 * <p>The picture is the upright one, as its file asks to be shown. A step's numbers are fractions of that
 * picture, never screen or file pixels, so the small picture on screen and the full one that is sent are
 * drawn from the same steps. A "view" point is a fraction of what is left to see, after the cuts and turns
 * made so far.
 */
final class PhotoEdit {
    /**
     * The most pixels of a picture that are decoded and drawn: 4096 by 3072, 48 MiB at four bytes each.
     * A 12 megapixel phone photo fits whole.
     */
    static final long MAX_PIXELS = 4096L * 3072;
    /** Bounds on the list, so that drawing it and holding it stay small. */
    static final int MAX_STEPS = 300, MAX_POINTS = 2000, MAX_WORDS = 200, MAX_LINES = 6;
    /** The shortest side a cut may leave, as a fraction of the picture as it was opened. */
    static final float MIN_CUT = 0.05f;
    /** Widths of the pen and sizes of the words, as fractions of the shorter side of what is seen. */
    static final float[] WIDTHS = {0.006f, 0.014f, 0.035f}, SIZES = {0.06f, 0.09f, 0.14f};
    static final String[] WIDTH_NAMES = {"Thin", "Medium", "Thick"}, SIZE_NAMES = {"Small", "Medium", "Large"};
    static final int[] COLORS = {0xffffffff, 0xff000000, 0xffe5383b, 0xffffca28, 0xff2e7d32, 0xff1565c0};
    static final String[] COLOR_NAMES = {"White", "Black", "Red", "Yellow", "Green", "Blue"};
    static final int LEFT = 0, TOP = 1, RIGHT = 2, BOTTOM = 3;

    /** A part of the upright picture. */
    static final class Area {
        final float left, top, right, bottom;

        Area(float left, float top, float right, float bottom) {
            this.left = left;
            this.top = top;
            this.right = right;
            this.bottom = bottom;
        }

        static final Area WHOLE = new Area(0, 0, 1, 1);

        float width() { return right - left; }
        float height() { return bottom - top; }
    }

    static final int TURN = 0, CUT = 1, STROKE = 2, TEXT = 3;

    /** One thing done. Only the fields of its kind are set. Never changed after it is made. */
    static final class Step {
        final int kind;
        /** {@link #CUT}: what is left, in the upright picture. */
        final Area area;
        /** {@link #STROKE}: x and y of each point in the upright picture. */
        final float[] points;
        /** {@link #TEXT}: the middle of the words in the upright picture. */
        final float x, y;
        /** The pen's width or the words' size, as a fraction of the shorter side of the upright picture. */
        final float size;
        final int color;
        final String text;
        /** {@link #TEXT}: the quarter turns in force when the words were put down, so they stood upright then. */
        final int turns;

        private Step(int kind, Area area, float[] points, float x, float y, float size, int color, String text,
                int turns) {
            this.kind = kind;
            this.area = area;
            this.points = points;
            this.x = x;
            this.y = y;
            this.size = size;
            this.color = color;
            this.text = text;
            this.turns = turns;
        }
    }

    /** The upright picture's size in pixels, which gives its shape. */
    final int width, height;
    private final List<Step> steps = new ArrayList<>();

    PhotoEdit(int width, int height) {
        this.width = width;
        this.height = height;
    }

    List<Step> steps() { return Collections.unmodifiableList(steps); }

    /** The steps as they are now, to come back to with {@link #restore}. */
    List<Step> snapshot() { return new ArrayList<>(steps); }

    void restore(List<Step> earlier) {
        steps.clear();
        steps.addAll(earlier);
    }

    /** Takes back the last step. False when there is none. */
    boolean undo() {
        if (steps.isEmpty()) return false;
        steps.remove(steps.size() - 1);
        return true;
    }

    /** Quarter turns clockwise in force, 0 to 3. */
    int turns() {
        int turns = 0;
        for (Step step : steps) if (step.kind == TURN) turns++;
        return turns % 4;
    }

    /** The part of the picture that is left. */
    Area area() {
        Area area = Area.WHOLE;
        for (Step step : steps) if (step.kind == CUT) area = step.area;
        return area;
    }

    /**
     * Whether the picture would come out other than it went in. Four turns, or a cut put back to the whole
     * picture, change nothing, and then the file is sent as it was.
     */
    boolean changed() {
        for (Step step : steps) if (step.kind == STROKE || step.kind == TEXT) return true;
        Area area = area();
        return turns() != 0 || area.left != 0 || area.top != 0 || area.right != 1 || area.bottom != 1;
    }

    private boolean add(Step step) {
        if (steps.size() >= MAX_STEPS) return false;
        steps.add(step);
        return true;
    }

    /** A quarter turn clockwise. */
    boolean turn() { return add(new Step(TURN, null, null, 0, 0, 0, 0, null, 0)); }

    /** Leaves the part of what is seen between these view points. False when that changes nothing. */
    boolean cut(float left, float top, float right, float bottom) {
        float[] a = source(clamp(left), clamp(top)), b = source(clamp(right), clamp(bottom));
        Area next = new Area(Math.min(a[0], b[0]), Math.min(a[1], b[1]), Math.max(a[0], b[0]), Math.max(a[1], b[1]));
        if (next.width() < MIN_CUT - 1e-4f || next.height() < MIN_CUT - 1e-4f) return false;
        Area now = area();
        if (near(next, now)) return false;
        return add(new Step(CUT, next, null, 0, 0, 0, 0, null, 0));
    }

    /** Shows the whole picture again. */
    boolean uncut() {
        if (near(area(), Area.WHOLE)) return false;
        return add(new Step(CUT, Area.WHOLE, null, 0, 0, 0, 0, null, 0));
    }

    private static boolean near(Area a, Area b) {
        return Math.abs(a.left - b.left) < 1e-4f && Math.abs(a.top - b.top) < 1e-4f
                && Math.abs(a.right - b.right) < 1e-4f && Math.abs(a.bottom - b.bottom) < 1e-4f;
    }

    /** A line of the pen through these view points, x then y. {@code width} is one of {@link #WIDTHS}. */
    boolean stroke(float[] view, int count, int color, float width) {
        Step made = line(view, count, color, width);
        return made != null && add(made);
    }

    /** The step {@link #stroke} would add, for showing a line while it is drawn. Null without a point. */
    Step line(float[] view, int count, int color, float width) {
        int points = Math.min(count / 2, MAX_POINTS);
        if (points < 1) return null;
        float[] made = new float[points * 2];
        for (int i = 0; i < points; i++) {
            float[] at = source(clamp(view[2 * i]), clamp(view[2 * i + 1]));
            made[2 * i] = at[0];
            made[2 * i + 1] = at[1];
        }
        return new Step(STROKE, null, made, 0, 0, ofPicture(width), color, null, 0);
    }

    /** Words with their middle at a view point. {@code size} is one of {@link #SIZES}. */
    boolean words(String text, float x, float y, int color, float size) {
        Step made = placed(text, x, y, color, size);
        return made != null && add(made);
    }

    /** The step {@link #words} would add, for showing words while they are placed. Null when there are none. */
    Step placed(String text, float x, float y, int color, float size) {
        String kept = words(text);
        if (kept.isEmpty()) return null;
        float[] at = source(clamp(x), clamp(y));
        return new Step(TEXT, null, null, at[0], at[1], ofPicture(size), color, kept, turns());
    }

    /** The words as they are drawn: no more than {@link #MAX_LINES} lines and {@link #MAX_WORDS} characters. */
    static String words(String typed) {
        if (typed == null) return "";
        String text = typed.trim();
        StringBuilder made = new StringBuilder();
        int lines = 1;
        for (int i = 0; i < text.length(); ) {
            int point = text.codePointAt(i);
            i += Character.charCount(point);
            if (point == '\r') continue;
            if (point == '\n' && ++lines > MAX_LINES) point = ' ';
            if (made.length() + Character.charCount(point) > MAX_WORDS) break;
            made.appendCodePoint(point);
        }
        return made.toString().trim();
    }

    /** A fraction of the shorter side of what is seen, as a fraction of the shorter side of the picture. */
    float ofPicture(float ofView) {
        Area area = area();
        float shorter = Math.min(area.width() * width, area.height() * height);
        return ofView * shorter / Math.min(width, height);
    }

    // ---- between what is seen and the picture ---------------------------------------------------

    /** The point of the upright picture under a view point. */
    float[] source(float u, float v) {
        Area area = area();
        float a, b;
        switch (turns()) {
            case 1: a = v; b = 1 - u; break;
            case 2: a = 1 - u; b = 1 - v; break;
            case 3: a = 1 - v; b = u; break;
            default: a = u; b = v;
        }
        return new float[] {area.left + a * area.width(), area.top + b * area.height()};
    }

    /** Where a point of the upright picture is seen. */
    float[] view(float x, float y) {
        Area area = area();
        float a = (x - area.left) / area.width(), b = (y - area.top) / area.height();
        switch (turns()) {
            case 1: return new float[] {1 - b, a};
            case 2: return new float[] {1 - a, 1 - b};
            case 3: return new float[] {b, 1 - a};
            default: return new float[] {a, b};
        }
    }

    /** The shape of what is seen: its width over its height. */
    float aspect() {
        Area area = area();
        float wide = area.width() * width, high = area.height() * height;
        return turns() % 2 == 0 ? wide / high : high / wide;
    }

    /** The size of what is seen, in pixels of an upright picture decoded at {@code w} by {@code h}. */
    int[] size(int w, int h) {
        Area area = area();
        int wide = Math.max(1, Math.round(area.width() * w)), high = Math.max(1, Math.round(area.height() * h));
        return turns() % 2 == 0 ? new int[] {wide, high} : new int[] {high, wide};
    }

    /**
     * The matrix that draws an upright picture of {@code w} by {@code h} pixels as it is seen, filling
     * {@code outWidth} by {@code outHeight}. Nine values in the order {@code android.graphics.Matrix} takes.
     */
    float[] matrix(int w, int h, float outWidth, float outHeight) {
        Area area = area();
        float left = area.left * w, top = area.top * h, wide = area.width() * w, high = area.height() * h;
        float[] turn;
        switch (turns()) {
            case 1: turn = new float[] {0, -1, high, 1, 0, 0, 0, 0, 1}; break;
            case 2: turn = new float[] {-1, 0, wide, 0, -1, high, 0, 0, 1}; break;
            case 3: turn = new float[] {0, 1, 0, -1, 0, wide, 0, 0, 1}; break;
            default: turn = new float[] {1, 0, 0, 0, 1, 0, 0, 0, 1};
        }
        boolean sideways = turns() % 2 == 1;
        float[] scale = {outWidth / (sideways ? high : wide), 0, 0, 0, outHeight / (sideways ? wide : high), 0, 0, 0, 1};
        float[] move = {1, 0, -left, 0, 1, -top, 0, 0, 1};
        return concat(scale, concat(turn, move));
    }

    /**
     * The matrix that draws a stored picture of {@code w} by {@code h} pixels upright, for the orientation
     * {@link MediaCleaner#turn} gives.
     */
    static float[] upright(int exif, int w, int h) {
        switch (exif) {
            case 2: return new float[] {-1, 0, w, 0, 1, 0, 0, 0, 1};
            case 3: return new float[] {-1, 0, w, 0, -1, h, 0, 0, 1};
            case 4: return new float[] {1, 0, 0, 0, -1, h, 0, 0, 1};
            case 5: return new float[] {0, 1, 0, 1, 0, 0, 0, 0, 1};
            case 6: return new float[] {0, -1, h, 1, 0, 0, 0, 0, 1};
            case 7: return new float[] {0, -1, h, -1, 0, w, 0, 0, 1};
            case 8: return new float[] {0, 1, 0, -1, 0, w, 0, 0, 1};
            default: return new float[] {1, 0, 0, 0, 1, 0, 0, 0, 1};
        }
    }

    /** {@code first} applied after {@code second}. */
    static float[] concat(float[] first, float[] second) {
        float[] made = new float[9];
        for (int row = 0; row < 3; row++)
            for (int column = 0; column < 3; column++)
                for (int i = 0; i < 3; i++) made[3 * row + column] += first[3 * row + i] * second[3 * i + column];
        return made;
    }

    // ---- the frame of a cut, in view fractions ----------------------------------------------------

    /** The smallest a frame gets on each side, so that there is something left to take hold of. */
    static final float MIN_FRAME = 0.1f;

    static float[] frame() { return new float[] {0, 0, 1, 1}; }

    /** The frame with one edge moved; {@code by} is positive toward the middle. */
    static float[] edge(float[] frame, int edge, float by) {
        float[] made = Arrays.copyOf(frame, 4);
        if (edge == LEFT) made[0] = Math.max(0, Math.min(made[0] + by, made[2] - MIN_FRAME));
        else if (edge == TOP) made[1] = Math.max(0, Math.min(made[1] + by, made[3] - MIN_FRAME));
        else if (edge == RIGHT) made[2] = Math.min(1, Math.max(made[2] - by, made[0] + MIN_FRAME));
        else made[3] = Math.min(1, Math.max(made[3] - by, made[1] + MIN_FRAME));
        return made;
    }

    /** The largest frame of a shape, width over height in pixels, in the middle of what is seen. */
    float[] shaped(float shape) {
        float ratio = shape / aspect();
        float w = Math.min(1, ratio), h = Math.min(1, 1 / ratio);
        return new float[] {(1 - w) / 2, (1 - h) / 2, (1 + w) / 2, (1 + h) / 2};
    }

    static float clamp(float value) { return Math.max(0, Math.min(1, value)); }

    // ---- what is decoded and written --------------------------------------------------------------

    /** The smallest power of two by which a picture is decoded so that it stays within {@code pixels}. */
    static int sample(int w, int h, long pixels) {
        int sample = 1;
        while ((long) ((w + sample - 1) / sample) * ((h + sample - 1) / sample) > pixels) sample *= 2;
        return sample;
    }

    /**
     * Whether the editor takes a file: a still JPEG, PNG or WebP. Drawing on a moving one would leave only its
     * first picture.
     */
    static boolean editable(String type, byte[] file) {
        if ("image/jpeg".equals(type)) return true;
        if ("image/webp".equals(type)) return !ChatMotion.animated(file);
        if (!"image/png".equals(type)) return false;
        // An animated PNG says so in a chunk before the picture's data.
        for (long at = 8; at + 8 <= file.length; ) {
            int i = (int) at;
            long length = (file[i] & 255L) << 24 | (file[i + 1] & 255) << 16 | (file[i + 2] & 255) << 8
                    | file[i + 3] & 255;
            if (file[i + 4] == 'a' && file[i + 5] == 'c' && file[i + 6] == 'T' && file[i + 7] == 'L') return false;
            if (file[i + 4] == 'I' && file[i + 5] == 'D' && file[i + 6] == 'A' && file[i + 7] == 'T') break;
            at += 12 + length;
        }
        return true;
    }

    /** The size a picture over {@link #MAX_PIXELS} comes out at, or null when it is decoded whole. */
    int[] scaled() {
        int sample = sample(width, height, MAX_PIXELS);
        return sample == 1 ? null : size((width + sample - 1) / sample, (height + sample - 1) / sample);
    }

    /** A picture with see-through parts stays a PNG; every other photo is written as a JPEG. */
    static String type(String source, boolean clear) {
        return clear && !"image/jpeg".equals(source) ? "image/png" : "image/jpeg";
    }

    /** The picker's name with the ending of what is written. */
    static String name(String name, String type) {
        int dot = name.lastIndexOf('.');
        String base = dot > 0 ? name.substring(0, dot) : name;
        return base + ("image/png".equals(type) ? ".png" : ".jpg");
    }
}
