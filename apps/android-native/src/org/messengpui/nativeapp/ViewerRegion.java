package org.messengpui.nativeapp;

/**
 * When a zoomed still photo needs a sharper part of its file, which part, at what sample size, and where the
 * decoded pixels go. A file's pixels are "stored"; the picture as shown, after its EXIF orientation (1 to 8),
 * is "upright". Every number here is an implementation choice. No Android classes, host-tested.
 */
final class ViewerRegion {
    /** Room kept beyond each edge of the screen, as a share of it, so a short pan needs no new decode. */
    static final float MARGIN = 1 / 8f;
    /** The most pixels decoded, as a multiple of the screen's: the screen with its margins. */
    static final float BUDGET = (1 + 2 * MARGIN) * (1 + 2 * MARGIN);
    /** The base picture counts as enlarged past this, and a region must be this much finer than it. */
    static final float ENLARGED = 1.05f, FINER = 1.2f;
    /** The longest side a decoded region may have. */
    static final int MAX_SIDE = 4096;

    private ViewerRegion() {}

    /** A part of the upright picture, in its own pixels. */
    static final class Plan {
        final int sample, left, top, right, bottom;
        /** What is on screen, which is all a held region has to hold. */
        final int seenLeft, seenTop, seenRight, seenBottom;

        Plan(int sample, int[] region, int[] seen) {
            this.sample = sample;
            left = region[0];
            top = region[1];
            right = region[2];
            bottom = region[3];
            seenLeft = seen[0];
            seenTop = seen[1];
            seenRight = seen[2];
            seenBottom = seen[3];
        }

        int[] region() { return new int[] {left, top, right, bottom}; }

        /** Whether a region decoded for this one is already as sharp and as wide as {@code next} asks. */
        boolean covers(Plan next) {
            return sample <= next.sample && left <= next.seenLeft && top <= next.seenTop
                    && right >= next.seenRight && bottom >= next.seenBottom;
        }
    }

    /**
     * The part to decode, or null when the pixels already decoded are enough. The picture is {@code shownWidth}
     * by {@code shownHeight} screen pixels with its corner at {@code (left, top)} in a view, {@code baseWidth}
     * pixels of it are decoded, and its file has {@code width} by {@code height} upright.
     */
    static Plan plan(float viewWidth, float viewHeight, float left, float top, float shownWidth, float shownHeight,
            int baseWidth, int width, int height) {
        if (viewWidth <= 0 || viewHeight <= 0 || shownWidth <= 0 || shownHeight <= 0 || baseWidth <= 0
                || width <= 0 || height <= 0 || shownWidth <= baseWidth * ENLARGED) return null;
        float seenLeft = Math.max(0, -left), seenTop = Math.max(0, -top);
        float seenRight = Math.min(shownWidth, viewWidth - left), seenBottom = Math.min(shownHeight, viewHeight - top);
        if (seenRight <= seenLeft || seenBottom <= seenTop) return null;
        float across = width / shownWidth, down = height / shownHeight;
        int[] seen = part(seenLeft, seenTop, seenRight, seenBottom, across, down, 1, width, height);
        // Enough pixels for the screen, then coarser while that is more than the screen is worth.
        int sample = 1;
        while (sample * 2 <= across) sample *= 2;
        double budget = (double) viewWidth * viewHeight * BUDGET;
        while (!fits(seen, sample, budget)) sample *= 2;
        if ((float) width / sample < baseWidth * FINER) return null;
        int[] region = seen;
        for (float margin = MARGIN; margin > MARGIN / 4; margin /= 2) {
            float x = viewWidth * margin, y = viewHeight * margin;
            int[] wider = part(Math.max(0, seenLeft - x), Math.max(0, seenTop - y),
                    Math.min(shownWidth, seenRight + x), Math.min(shownHeight, seenBottom + y),
                    across, down, sample, width, height);
            if (fits(wider, sample, budget)) {
                region = wider;
                break;
            }
        }
        return new Plan(sample, region, seen);
    }

    /** Screen pixels of the shown picture to upright pixels, outwards to whole samples. */
    private static int[] part(float left, float top, float right, float bottom, float across, float down,
            int sample, int width, int height) {
        return new int[] {
                (int) (left * across) / sample * sample,
                (int) (top * down) / sample * sample,
                Math.min(width, (int) Math.ceil(right * across / sample) * sample),
                Math.min(height, (int) Math.ceil(bottom * down / sample) * sample)};
    }

    private static boolean fits(int[] part, int sample, double budget) {
        double x = (double) (part[2] - part[0]) / sample, y = (double) (part[3] - part[1]) / sample;
        return x <= MAX_SIDE && y <= MAX_SIDE && x * y <= budget;
    }

    // ---- orientation -----------------------------------------------------------------------------

    /** Orientations 5 to 8 lie on their side. */
    static boolean turned(int orientation) { return orientation >= 5 && orientation <= 8; }

    /** Where the stored point {@code (x, y)} of a {@code width} by {@code height} file is upright. */
    static float[] upright(int orientation, float x, float y, int width, int height) {
        switch (orientation) {
            case 2: return new float[] {width - x, y};
            case 3: return new float[] {width - x, height - y};
            case 4: return new float[] {x, height - y};
            case 5: return new float[] {y, x};
            case 6: return new float[] {height - y, x};
            case 7: return new float[] {height - y, width - x};
            case 8: return new float[] {y, width - x};
            default: return new float[] {x, y};
        }
    }

    /** The stored rectangle that shows as {@code part} upright. {@code width} and {@code height} are stored. */
    static int[] stored(int orientation, int[] part, int width, int height) {
        int left = part[0], top = part[1], right = part[2], bottom = part[3];
        switch (orientation) {
            case 2: return new int[] {width - right, top, width - left, bottom};
            case 3: return new int[] {width - right, height - bottom, width - left, height - top};
            case 4: return new int[] {left, height - bottom, right, height - top};
            case 5: return new int[] {top, left, bottom, right};
            case 6: return new int[] {top, height - right, bottom, height - left};
            case 7: return new int[] {width - bottom, height - right, width - top, height - left};
            case 8: return new int[] {width - bottom, left, width - top, right};
            default: return new int[] {left, top, right, bottom};
        }
    }

    /**
     * The nine values of the matrix that lays a bitmap, decoded from the stored rectangle {@code part}, onto a
     * {@code contentWidth} by {@code contentHeight} upright picture.
     */
    static float[] place(int orientation, int[] part, int width, int height, int bitmapWidth, int bitmapHeight,
            float contentWidth, float contentHeight) {
        float perX = (float) (part[2] - part[0]) / bitmapWidth, perY = (float) (part[3] - part[1]) / bitmapHeight;
        float scaleX = contentWidth / (turned(orientation) ? height : width);
        float scaleY = contentHeight / (turned(orientation) ? width : height);
        float[] origin = upright(orientation, part[0], part[1], width, height);
        float[] right = upright(orientation, part[0] + perX, part[1], width, height);
        float[] below = upright(orientation, part[0], part[1] + perY, width, height);
        return new float[] {
                (right[0] - origin[0]) * scaleX, (below[0] - origin[0]) * scaleX, origin[0] * scaleX,
                (right[1] - origin[1]) * scaleY, (below[1] - origin[1]) * scaleY, origin[1] * scaleY,
                0, 0, 1};
    }

    /** Whether the base picture has the file's upright shape, give or take the rounding of its decode. */
    static boolean sameShape(int width, int height, int baseWidth, int baseHeight) {
        return Math.abs((long) width * baseHeight - (long) height * baseWidth) <= (long) width + height;
    }

    // ---- which files -----------------------------------------------------------------------------

    static final int OTHER = 0, JPEG = 1, PNG = 2, WEBP = 3;

    static int format(byte[] data) {
        if (at(data, 0, "\u00ff\u00d8\u00ff")) return JPEG;
        if (at(data, 0, "\u0089PNG\r\n\032\n")) return PNG;
        if (at(data, 0, "RIFF") && at(data, 8, "WEBP")) return WEBP;
        return OTHER;
    }

    /**
     * The orientation the base decode applied, which a region has to repeat, or 0 to leave this file alone.
     * Below API 28 the base applies none. From 28 it applies a JPEG's own {@code tag}. A PNG or WebP with
     * EXIF data is left alone, as it is not certain the base applied it.
     */
    static int orientation(int sdk, byte[] data, int tag) {
        int format = format(data);
        if (format == OTHER) return 0;
        if (sdk < 28) return 1;
        if (format == JPEG) return tag >= 1 && tag <= 8 ? tag : 1;
        return hasChunk(data, format) ? 0 : 1;
    }

    /** Whether a PNG has an {@code eXIf} chunk, or a WebP an {@code EXIF} or animation one. */
    private static boolean hasChunk(byte[] data, int format) {
        long at = format == PNG ? 8 : 12;
        while (at + 8 <= data.length) {
            int i = (int) at;
            long size = 0;
            for (int n = 0; n < 4; n++)
                size = size << 8 | data[i + (format == PNG ? n : 7 - n)] & 255;
            if (format == PNG ? at(data, i + 4, "eXIf") : at(data, i, "EXIF") || at(data, i, "ANIM")) return true;
            at += format == PNG ? size + 12 : size + (size & 1) + 8;
        }
        return false;
    }

    private static boolean at(byte[] data, int start, String text) {
        if (data == null || data.length - start < text.length()) return false;
        for (int i = 0; i < text.length(); i++) if ((data[start + i] & 255) != text.charAt(i)) return false;
        return true;
    }
}
