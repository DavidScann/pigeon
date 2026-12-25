package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.view.View;

/** The app's own mark on its round ground. Written by tools/brand/pigeon.py. */
final class PigeonView extends View {
    /** A color without its alpha, then the corners of one facet; back to front. */
    private static final float[][] FACETS = {
        {0xA9C3DB, 55.8f, 53.55f, 65.7f, 51.75f, 69.3f, 30.15f, 61.2f, 36.45f},
        {0x94B2CE, 55.8f, 53.55f, 61.2f, 36.45f, 56.7f, 41.85f},
        {0xC9DAEA, 39.6f, 63.45f, 21.6f, 64.35f, 23.4f, 71.55f},
        {0xE6EEF6, 39.6f, 63.45f, 23.4f, 71.55f, 28.8f, 77.85f},
        {0xB5CCE0, 39.6f, 63.45f, 28.8f, 77.85f, 44.1f, 73.35f},
        {0xF4F8FB, 39.6f, 63.45f, 51.3f, 53.55f, 60.3f, 66.15f, 44.1f, 73.35f},
        {0xC9DAEA, 44.1f, 73.35f, 60.3f, 66.15f, 58.5f, 79.65f},
        {0xDCE7F1, 60.3f, 66.15f, 73.8f, 70.65f, 58.5f, 79.65f},
        {0xDCE7F1, 51.3f, 53.55f, 64.8f, 49.95f, 60.3f, 66.15f},
        {0xFFFFFF, 64.8f, 49.95f, 67.5f, 43.65f, 73.8f, 41.85f, 76.5f, 54.45f},
        {0xE6EEF6, 73.8f, 41.85f, 79.2f, 45.45f, 80.1f, 50.85f, 76.5f, 54.45f},
        {0x5FB9A2, 64.8f, 49.95f, 60.3f, 66.15f, 70.2f, 59.85f},
        {0xA78BC9, 60.3f, 66.15f, 70.2f, 59.85f, 77.4f, 61.65f, 73.8f, 70.65f},
        {0x8AD0BD, 64.8f, 49.95f, 70.2f, 59.85f, 77.4f, 61.65f, 76.5f, 54.45f},
        {0xF2A65A, 80.1f, 48.15f, 85.5f, 52.65f, 78.75f, 53.1f},
        {0xFFFFFF, 79.56f, 46.89f, 82.26f, 49.95f, 79.2f, 50.85f},
        {0xFFFFFF, 44.1f, 62.55f, 61.2f, 58.05f, 54f, 41.85f, 37.8f, 45.45f},
        {0xE6EEF6, 37.8f, 45.45f, 54f, 41.85f, 48.6f, 31.95f, 36f, 23.85f},
        {0xC9DAEA, 37.8f, 45.45f, 36f, 23.85f, 27f, 37.35f},
        {0xD5E2EE, 44.1f, 62.55f, 37.8f, 45.45f, 27f, 37.35f, 31.5f, 50.85f},
        {0x5B82A8, 39.96f, 49.5f, 55.44f, 46.71f, 56.7f, 49.41f, 40.86f, 52.65f},
        {0x5B82A8, 41.76f, 55.53f, 58.14f, 52.47f, 59.22f, 54.99f, 42.66f, 58.59f},
    };
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path[] facets = new Path[FACETS.length];

    PigeonView(Context context) {
        super(context);
        paint.setStyle(Paint.Style.FILL_AND_STROKE);
        paint.setStrokeWidth(.2f);
        for (int i = 0; i < facets.length; i++) {
            Path path = facets[i] = new Path();
            path.moveTo(FACETS[i][1], FACETS[i][2]);
            for (int at = 3; at < FACETS[i].length; at += 2) path.lineTo(FACETS[i][at], FACETS[i][at + 1]);
            path.close();
        }
    }

    @Override protected void onDraw(Canvas canvas) {
        float size = Math.min(getWidth(), getHeight());
        canvas.save();
        canvas.translate((getWidth() - size) / 2, (getHeight() - size) / 2);
        // The icon keeps a margin that a launcher cuts away; 72 of its 108 units are what is seen.
        canvas.scale(size / 72f, size / 72f);
        canvas.translate(-18, -18);
        circle(canvas, 0x22314A, 54, 54, 35.9f);
        for (int i = 0; i < facets.length; i++) {
            paint.setColor(0xFF000000 | (int) FACETS[i][0]);
            canvas.drawPath(facets[i], paint);
        }
        circle(canvas, 0xF27B35, 74.7f, 47.79f, 2.07f);
        circle(canvas, 0x1D232C, 74.7f, 47.79f, 0.99f);
        canvas.restore();
    }

    private void circle(Canvas canvas, int color, float x, float y, float radius) {
        paint.setColor(0xFF000000 | color);
        canvas.drawCircle(x, y, radius, paint);
    }
}
