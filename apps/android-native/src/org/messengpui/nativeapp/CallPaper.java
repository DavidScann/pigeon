package org.messengpui.nativeapp;

import android.animation.TimeAnimator;
import android.animation.ValueAnimator;
import android.graphics.Canvas;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.graphics.RadialGradient;
import android.graphics.Shader;
import android.graphics.drawable.Drawable;

/**
 * The ground of a call: paper folded into a flower around the other person's picture, in the picture's colors. How
 * it is folded is worked out in Rust ({@code messenger-app}, {@code paper}), once for a size of screen.
 */
final class CallPaper extends Drawable {
    private static final int EACH = 8;
    /** One breath of the flower, how far its layers turn and grow in it, and how long it takes to begin and to rest. */
    private static final float BREATH_MS = 3_600, TURN = 2.4f, GROW = .025f, REST_MS = 300;

    private final int[] pixels;
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.DITHER_FLAG);
    private Path[] flaps = {};
    private Shader[] colors = {}, shadows = {};
    private float[] reaches = {};
    private float x, y;
    private final int ground;
    private boolean waiting;
    private TimeAnimator clock;
    private float strength, breath;

    CallPaper(int[] pixels) {
        this.pixels = pixels;
        // The keys need it before anything has a size, on which it does not depend.
        float[] sheet = NativeLook.foldNative(pixels, 1, 0, 0, 1);
        ground = sheet == null ? 0xff1b1e23 : color(sheet[0]);
        // Each flap reaches a hair over its edge, or the creases would let the ground through.
        paint.setStrokeWidth(1);
    }

    /** Folds it around the picture. */
    void around(float x, float y, float radius) {
        this.x = x;
        this.y = y;
        float[] sheet = NativeLook.foldNative(pixels, getBounds().height(), x, y, radius);
        if (sheet == null || radius <= 0) return;
        int many = (int) sheet[1], layers = (sheet.length - 2) / (1 + many * EACH);
        flaps = new Path[layers * many];
        colors = new Shader[layers * many];
        reaches = new float[layers + 1];
        shadows = new Shader[layers + 1];
        int at = 2;
        for (int layer = 0; layer < layers; layer++) {
            reaches[layer] = 1.12f * sheet[at++];
            shadows[layer] = shadow(reaches[layer], .55f);
            for (int i = 0; i < many; i++, at += EACH) {
                Path flap = flaps[layer * many + i] = new Path();
                flap.moveTo(x, y);
                flap.lineTo(sheet[at], sheet[at + 1]);
                flap.lineTo(sheet[at + 2], sheet[at + 3]);
                flap.close();
                colors[layer * many + i] = new LinearGradient(sheet[at + 4], sheet[at + 5], sheet[at], sheet[at + 1],
                        color(sheet[at + 6]), color(sheet[at + 7]), Shader.TileMode.CLAMP);
            }
        }
        // And one of the picture on the innermost.
        reaches[layers] = 1.24f * radius;
        shadows[layers] = shadow(reaches[layers], .78f);
        invalidateSelf();
    }

    private Shader shadow(float reach, float full) {
        return new RadialGradient(x, y, reach, new int[]{0x50000000, 0x50000000, 0}, new float[]{0, full, 1}, Shader.TileMode.CLAMP);
    }

    private static int color(float exact) { return 0xff000000 | (int) exact; }

    /** What fits on it, as for a menu: white can be read there. */
    int ground() { return ground; }

    /**
     * The flower breathes for as long as someone is waited for, then comes to rest. With animations off in the
     * phone's settings it never moves.
     */
    void waiting(boolean on) {
        waiting = on;
        if (!on || clock != null || !ValueAnimator.areAnimatorsEnabled()) return;
        clock = new TimeAnimator();
        clock.setTimeListener((animation, total, passed) -> {
            breath += passed / BREATH_MS;
            strength = Math.max(0, Math.min(1, strength + (waiting ? passed : -passed) / REST_MS));
            if (strength == 0 && !waiting) stop();
            invalidateSelf();
        });
        clock.start();
    }

    /** It is no longer seen. */
    void stop() {
        if (clock != null) clock.cancel();
        clock = null;
        strength = 0;
    }

    @Override public void draw(Canvas canvas) {
        canvas.drawColor(ground);
        int layers = reaches.length - 1;
        for (int layer = 0; layer <= layers; layer++) {
            paint.setStyle(Paint.Style.FILL);
            paint.setShader(shadows[layer]);
            canvas.drawCircle(x, y, reaches[layer], paint);
            if (layer == layers) break;
            int save = canvas.save();
            // One layer after the other, each against the one under it.
            float wave = (float) Math.sin(2 * Math.PI * (breath - layer * .12f)) * strength, grown = 1 + GROW * wave;
            canvas.rotate((layer % 2 == 0 ? TURN : -TURN) * wave, x, y);
            canvas.scale(grown, grown, x, y);
            paint.setStyle(Paint.Style.FILL_AND_STROKE);
            for (int i = layer * flaps.length / layers; i < (layer + 1) * flaps.length / layers; i++) {
                paint.setShader(colors[i]);
                canvas.drawPath(flaps[i], paint);
            }
            canvas.restoreToCount(save);
        }
    }

    @Override public void setAlpha(int alpha) { /* It is what everything else is on. */ }
    @Override public void setColorFilter(android.graphics.ColorFilter filter) { /* None. */ }
    @Override public int getOpacity() { return PixelFormat.OPAQUE; }
}
