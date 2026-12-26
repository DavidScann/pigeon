package org.messengpui.nativeapp;

import android.animation.TimeInterpolator;

/**
 * A spring as a pace for an animation, told as Apple's are: by how long it feels and how much it bounces, from 0
 * for none. Apple finds 0.15 calm and 0.3 lively. Animations that are turned off in Android jump to their end.
 */
final class Spring implements TimeInterpolator {
    static final Spring CALM = new Spring(400, 0.15f), LIVELY = new Spring(450, 0.35f);

    /** How long the animation has to run for the spring to come to rest, in milliseconds. */
    final long lasts;
    private final double damping, speed;

    Spring(int feels, float bounce) {
        damping = 1 - bounce;
        speed = 2 * Math.PI / feels;
        // Until less than a two-hundredth of the way is left.
        lasts = Math.round(Math.log(200) / (damping * speed));
    }

    @Override public float getInterpolation(float share) {
        if (share <= 0) return 0;
        if (share >= 1) return 1;
        double at = share * lasts, bent = Math.sqrt(1 - damping * damping), turn = speed * bent * at;
        return (float) (1 - Math.exp(-damping * speed * at) * (Math.cos(turn) + damping / bent * Math.sin(turn)));
    }
}
