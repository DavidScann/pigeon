package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.view.View;
import android.view.animation.LinearInterpolator;

/** The app's own mark, without a ground. Written by tools/brand/pigeon.py. */
final class PigeonView extends View {
    /** The colors on black and on white, without alpha, then the corners of one facet; back to front. */
    private static final float[][] FACETS = {
        {0xF2A65A, 0xF2A65A, 75.7f, 55.63f, 75.99f, 55.59f, 76.27f, 55.48f, 76.51f, 55.29f, 76.69f, 55.06f, 76.81f, 54.78f, 76.85f, 54.48f, 76.81f, 54.18f, 76.69f, 53.9f, 76.51f, 53.67f, 71.71f, 48.87f, 71.89f, 49.1f, 72.01f, 49.38f, 72.05f, 49.68f, 72.05f, 55.63f},
        {0xDCE7F1, 0xB5CCE0, 34.56f, 58.47f, 34.38f, 58.7f, 34.26f, 58.98f, 34.25f, 59.06f, 38.99f, 54.32f, 38.92f, 54.33f, 38.64f, 54.44f, 38.4f, 54.63f},
        {0xDCE7F1, 0xB5CCE0, 59.95f, 72.76f, 60.19f, 72.57f, 66.77f, 66f, 59.38f, 66f, 55.54f, 69.84f, 55.54f, 65.23f, 51.7f, 65.23f, 50.9f, 65.13f, 50.16f, 64.82f, 49.52f, 64.33f, 39.48f, 54.29f, 39.41f, 54.29f, 57.84f, 72.72f, 57.76f, 72.91f, 59.38f, 72.91f, 59.67f, 72.87f},
        {0xB5CCE0, 0x8FAECB, 34.22f, 59.28f, 34.26f, 59.58f, 34.38f, 59.86f, 34.56f, 60.09f, 47.04f, 72.57f, 47.28f, 72.76f, 47.56f, 72.87f, 47.86f, 72.91f, 57.76f, 72.91f, 57.84f, 72.72f, 39.41f, 54.29f, 39.22f, 54.29f, 38.99f, 54.32f, 34.25f, 59.06f},
        {0x5FB9A2, 0x5FB9A2, 60.53f, 54.48f, 60.53f, 62.16f, 60.42f, 62.96f, 60.12f, 63.7f, 59.63f, 64.33f, 58.99f, 64.82f, 58.25f, 65.13f, 57.46f, 65.23f, 55.54f, 65.23f, 55.54f, 69.84f, 70.9f, 54.48f},
        {0xA78BC9, 0xA78BC9, 71.71f, 61.05f, 71.89f, 60.82f, 72.01f, 60.54f, 72.05f, 60.24f, 72.05f, 54.48f, 70.9f, 54.48f, 59.38f, 66f, 66.77f, 66f},
        {0xF4F8FB, 0xC9D8E6, 72.05f, 49.68f, 72.01f, 49.38f, 71.89f, 49.1f, 71.71f, 48.87f, 65.95f, 43.11f, 65.71f, 42.92f, 65.43f, 42.81f, 65.14f, 42.77f, 62.26f, 42.77f, 61.96f, 42.81f, 61.68f, 42.92f, 61.44f, 43.11f, 60.43f, 44.12f, 60.53f, 44.88f, 60.53f, 54.48f, 72.05f, 54.48f},
        {0xCFDDEA, 0xA9C2D8, 39.06f, 50.94f, 39.18f, 51.22f, 39.36f, 51.45f, 50.88f, 62.97f, 51.12f, 63.16f, 51.4f, 63.27f, 51.7f, 63.31f, 57.46f, 63.31f, 57.75f, 63.27f, 58.03f, 63.16f, 58.27f, 62.97f, 58.45f, 62.74f, 58.57f, 62.46f, 58.61f, 62.16f, 58.61f, 53.71f, 39.36f, 34.47f, 39.18f, 34.7f, 39.06f, 34.98f, 39.02f, 35.28f, 39.02f, 50.64f},
        {0x5B82A8, 0x5B82A8, 42.72f, 54.81f, 48.34f, 49.2f, 46.42f, 47.28f, 40.8f, 52.89f},
        {0x5B82A8, 0x5B82A8, 46.56f, 58.65f, 52.18f, 53.04f, 50.26f, 51.12f, 44.64f, 56.73f},
        {0xFFFFFF, 0xDCE7F1, 58.61f, 44.88f, 58.57f, 44.58f, 58.45f, 44.3f, 58.27f, 44.07f, 48.67f, 34.47f, 48.43f, 34.28f, 48.15f, 34.17f, 47.86f, 34.13f, 40.18f, 34.13f, 39.88f, 34.17f, 39.6f, 34.28f, 39.36f, 34.47f, 58.61f, 53.71f},
    };
    /** The wing's facets are the last ones. */
    private static final int WING = 7;
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path[] facets = new Path[FACETS.length];

    private final int shade;
    private ValueAnimator flapping;
    /** How far the wing is folded down, 0 to 1. */
    private float beat;

    PigeonView(Context context, boolean dark) {
        super(context);
        shade = dark ? 0 : 1;
        paint.setStyle(Paint.Style.FILL_AND_STROKE);
        paint.setStrokeWidth(.15f);
        for (int i = 0; i < facets.length; i++) {
            Path path = facets[i] = new Path();
            path.moveTo(FACETS[i][2], FACETS[i][3]);
            for (int at = 4; at < FACETS[i].length; at += 2) path.lineTo(FACETS[i][at], FACETS[i][at + 1]);
            path.close();
        }
    }

    /** Three wing beats, each smaller than the last. */
    void flap() {
        if (flapping != null || !ValueAnimator.areAnimatorsEnabled()) return;
        flapping = ValueAnimator.ofFloat(0, 1).setDuration(780);
        flapping.setInterpolator(new LinearInterpolator());
        flapping.addUpdateListener(animation -> {
            float at = animation.getAnimatedFraction();
            if (at >= 1) flapping = null;
            beat = at >= 1 ? 0 : (float) ((1 - Math.cos(at * 6 * Math.PI)) / 2) * (1 - .4f * at);
            invalidate();
        });
        flapping.start();
    }

    @Override protected void onDetachedFromWindow() {
        if (flapping != null) flapping.cancel();
        flapping = null;
        beat = 0;
        super.onDetachedFromWindow();
    }

    @Override protected void onDraw(Canvas canvas) {
        float size = Math.min(getWidth(), getHeight());
        canvas.save();
        canvas.translate((getWidth() - size) / 2, (getHeight() - size) / 2);
        // The icon's units; the 46 around the pigeon itself.
        canvas.scale(size / 46f, size / 46f);
        canvas.translate(-32.5f, -30.5f - 2.5f * beat);
        draw(canvas, 0, WING);
        circle(canvas, 0x22314A, 64.66f, 50.16f, 2.11f);
        // The wing folds down over its lower edge.
        canvas.scale(1, 1 - .7f * beat, 0, 62);
        canvas.rotate(-8 * beat, 57, 62);
        draw(canvas, WING, facets.length);
        canvas.restore();
    }

    private void draw(Canvas canvas, int from, int to) {
        for (int i = from; i < to; i++) {
            paint.setColor(0xFF000000 | (int) FACETS[i][shade]);
            canvas.drawPath(facets[i], paint);
        }
    }

    private void circle(Canvas canvas, int color, float x, float y, float radius) {
        paint.setColor(0xFF000000 | color);
        canvas.drawCircle(x, y, radius, paint);
    }
}
