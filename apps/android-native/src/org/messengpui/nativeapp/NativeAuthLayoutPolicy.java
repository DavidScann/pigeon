package org.messengpui.nativeapp;

/** Reference-canvas sizing for the native authentication pages. */
final class NativeAuthLayoutPolicy {
    private NativeAuthLayoutPolicy() {}

    static int contentWidth(int viewportWidth, int leftInset, int rightInset, float density) {
        if (!Float.isFinite(density) || density <= 0) density = 1;
        long available = (long) viewportWidth - Math.max(0, leftInset) - Math.max(0, rightInset);
        int maximum = Math.max(1, Math.round(480 * density));
        return (int) Math.max(1, Math.min(available, maximum));
    }

    static int cancelDialogWidth(int contentWidth) {
        // Recompute the 940px reference dialog from the current safe canvas.
        return Math.max(1, Math.round(940f * contentWidth / 1080f));
    }

    static float loginCanvasHeight(int viewportHeight, int contentWidth) {
        if (contentWidth <= 0) return 2000;
        return Math.max(2000, Math.max(0, viewportHeight) * (1080f / contentWidth));
    }

    // The safe viewport already excludes the gesture bar. Measured from the
    // bottom of the 2337 px usable area in the 1080 x 2400 returning login.
    static float loginCreateTop(float canvasHeight) { return canvasHeight - 249; }
    static float loginFooterTop(float canvasHeight) { return canvasHeight - 86; }

    static int languageSheetTop(int viewport, int preferredTop, int minimumHeight) {
        int available = Math.max(0, viewport) - Math.max(1, minimumHeight);
        return Math.max(0, Math.min(preferredTop, available));
    }

    static boolean scrollLanguageHeader(int viewport, int minimumHeight) {
        return viewport < minimumHeight;
    }

    static boolean requiresTextReflow(float fontScale) {
        return Float.isFinite(fontScale) && fontScale > 1f;
    }

    /** Flow measured rows in visual order; a hidden row takes no space. */
    static int[] flowTops(int[] preferredTops, int[] measuredHeights, int[] gaps, boolean[] visible) {
        int count = preferredTops.length;
        if (measuredHeights.length != count || gaps.length != count || visible.length != count) {
            throw new IllegalArgumentException("Auth row dimensions must have equal lengths");
        }
        int[] tops = new int[count];
        long previousBottom = 0;
        boolean hasPrevious = false;
        for (int i = 0; i < count; i++) {
            if (!visible[i]) {
                tops[i] = -1;
                continue;
            }
            long next = Math.max(0, preferredTops[i]);
            if (hasPrevious) next = Math.max(next, previousBottom + Math.max(0, gaps[i]));
            tops[i] = (int) Math.min(Integer.MAX_VALUE, next);
            previousBottom = Math.min(Integer.MAX_VALUE, (long) tops[i] + Math.max(0, measuredHeights[i]));
            hasPrevious = true;
        }
        return tops;
    }
}
