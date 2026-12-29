package org.messengpui.nativeapp;

/** Where the pictures of {@link AccountCarousel} stand and where a drag ends. No Android classes, host-tested. */
final class CarouselMath {
    /** Between two pictures, and the size of one at the side beside that of the middle one. */
    static final float GAP = 104, SIDE = 0.56f;
    /** Faster than this, in dp a second, is a flick to the next one. */
    static final float FLICK = 350;
    /** Past its ends, and while it cannot turn, it follows the finger by this part. */
    private static final float STIFF = 0.25f;

    private CarouselMath() {}

    static float scale(float away) { return 1 - (1 - SIDE) * Math.min(1, Math.abs(away)); }

    /** {@code held} is while no other account can be opened. */
    static float alpha(float away, boolean held) {
        float far = Math.abs(away);
        return far > 1.9f ? 0 : 1 - (held ? 0.75f : 0.45f) * Math.min(1, far);
    }

    /** Of the name below: it goes before the next one comes. */
    static float nameAlpha(float at) { return 1 - Math.min(1, Math.abs(at - Math.round(at)) * 2.4f); }

    /** How far it is turned when the finger went from {@code from} by {@code moved} pictures. */
    static float dragged(float from, float moved, int last, boolean held) {
        if (held) return from + moved * STIFF;
        float at = from + moved;
        return at < 0 ? at * STIFF : at > last ? last + (at - last) * STIFF : at;
    }

    /** The picture it comes to rest at. {@code velocity} in dp a second, more for later pictures. */
    static int rest(float from, float at, float velocity, int last, boolean held) {
        int before = Math.round(from);
        // What was pulled against the stiffness still says what the finger meant.
        float meant = held ? from + (at - from) / STIFF : at;
        int to = Math.abs(velocity) > FLICK ? before + (velocity > 0 ? 1 : -1) : Math.round(meant);
        return Math.max(0, Math.min(last, Math.max(before - 1, Math.min(before + 1, to))));
    }
}
