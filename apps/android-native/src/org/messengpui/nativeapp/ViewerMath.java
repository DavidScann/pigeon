package org.messengpui.nativeapp;

/**
 * Zoom, pan, page-turn and drag-to-close rules of the full-screen media viewer. Every number here is an
 * implementation choice. No Android classes, host-tested.
 */
final class ViewerMath {
    /** Times the size that fits the screen. */
    static final float MAX_ZOOM = 4f, DOUBLE_TAP_ZOOM = 2.5f;
    /** The longest side a picture is decoded to, whatever the screen. */
    static final int DECODE_LIMIT = 1600;
    /** Steps through a newest-first list. */
    static final int OLDER = 1, STAY = 0, NEWER = -1;
    /** What a drag has turned into. */
    static final int UNDECIDED = 0, SIDEWAYS = 1, DOWN = 2;

    private ViewerMath() {}

    static int decodeEdge(int screenWidth, int screenHeight) {
        int longest = Math.max(screenWidth, screenHeight);
        return longest <= 0 ? DECODE_LIMIT : Math.min(DECODE_LIMIT, longest);
    }

    /** The size of {@code width} by {@code height} content fitted inside a box, never below one pixel. */
    static int[] fit(int width, int height, int boxWidth, int boxHeight) {
        if (width <= 0 || height <= 0 || boxWidth <= 0 || boxHeight <= 0) return new int[] {1, 1};
        float scale = Math.min((float) boxWidth / width, (float) boxHeight / height);
        return new int[] {Math.max(1, Math.round(width * scale)), Math.max(1, Math.round(height * scale))};
    }

    /** A vertical drag counts only downwards; an upward one stays undecided. */
    static int axis(float dx, float dy, float slop) {
        if (Math.abs(dx) <= slop && Math.abs(dy) <= slop) return UNDECIDED;
        if (Math.abs(dx) >= Math.abs(dy)) return SIDEWAYS;
        return dy > 0 ? DOWN : UNDECIDED;
    }

    /**
     * The step a released sideways drag asks for. Older sits on the left, or on the right in a
     * right-to-left layout.
     */
    static int step(float dx, float velocity, float width, float slop, float fling, boolean rtl) {
        if (width <= 0 || Math.abs(dx) <= slop) return STAY;
        boolean fast = Math.abs(velocity) >= fling;
        // A flick back towards where it started takes the turn back.
        if (fast && velocity > 0 != dx > 0) return STAY;
        if (!fast && Math.abs(dx) <= width / 3) return STAY;
        boolean rightwards = dx > 0;
        return rightwards != rtl ? OLDER : NEWER;
    }

    /** Which side, -1 left or 1 right, the neighbour {@code step} away waits on. */
    static int side(int step, boolean rtl) {
        return step == OLDER != rtl ? -1 : 1;
    }

    /** A drag towards a side with nothing there moves a quarter as far. */
    static float resist(float dx, boolean neighbour) { return neighbour ? dx : dx / 4; }

    static boolean dismisses(float dy, float velocity, float height, float slop, float fling) {
        if (height <= 0 || dy <= slop || velocity <= -fling) return false;
        return velocity >= fling || dy > height / 4;
    }

    /** How opaque the black surface is while being dragged down. */
    static float backdrop(float dy, float height) {
        if (height <= 0 || dy <= 0) return 1;
        return Math.max(0.2f, 1 - dy / height);
    }

    /** A picture's zoom and position. At scale 1 it fits the view and is centred. */
    static final class Zoom {
        private float viewWidth, viewHeight, width, height;
        private float scale = 1, x, y;

        /** A new view or content size starts again from the fitted picture. */
        void size(float newViewWidth, float newViewHeight, float newWidth, float newHeight) {
            if (newViewWidth == viewWidth && newViewHeight == viewHeight && newWidth == width
                    && newHeight == height) return;
            viewWidth = newViewWidth;
            viewHeight = newViewHeight;
            width = newWidth;
            height = newHeight;
            reset();
        }

        void reset() {
            scale = 1;
            x = 0;
            y = 0;
        }

        private float fitted() {
            return width <= 0 || height <= 0 || viewWidth <= 0 || viewHeight <= 0 ? 1
                    : Math.min(viewWidth / width, viewHeight / height);
        }

        float scale() { return scale; }
        /** Content pixels to view pixels. */
        float drawScale() { return fitted() * scale; }
        float left() { return (viewWidth - width * drawScale()) / 2 + x; }
        float top() { return (viewHeight - height * drawScale()) / 2 + y; }
        boolean zoomed() { return scale > 1.001f; }

        /** Scales by {@code factor}, keeping the content under {@code (focusX, focusY)} where it is. */
        void pinch(float factor, float focusX, float focusY) {
            if (factor > 0 && !Float.isInfinite(factor)) zoomTo(scale * factor, focusX, focusY);
        }

        void pan(float dx, float dy) {
            x += dx;
            y += dy;
            limit();
        }

        /** In about the tapped point, or all the way out again. */
        void doubleTap(float tapX, float tapY) {
            if (zoomed()) reset();
            else zoomTo(DOUBLE_TAP_ZOOM, tapX, tapY);
        }

        private void zoomTo(float target, float focusX, float focusY) {
            float next = Math.max(1, Math.min(MAX_ZOOM, target));
            float ratio = next / scale;
            float centreX = viewWidth / 2 + x, centreY = viewHeight / 2 + y;
            x = focusX + (centreX - focusX) * ratio - viewWidth / 2;
            y = focusY + (centreY - focusY) * ratio - viewHeight / 2;
            scale = next;
            limit();
        }

        /** No gap opens at an edge the picture reaches past; a smaller side stays centred. */
        private void limit() {
            float overX = Math.max(0, (width * drawScale() - viewWidth) / 2);
            float overY = Math.max(0, (height * drawScale() - viewHeight) / 2);
            x = Math.max(-overX, Math.min(overX, x));
            y = Math.max(-overY, Math.min(overY, y));
        }
    }
}
