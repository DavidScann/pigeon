package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.view.View;

/** The app's name in the folded paper of its mark. Written by tools/brand/pigeon.py. */
final class PigeonName extends View {
    /** Its box, in the units of the faces. The letters' middle is the box's middle. */
    static final float WIDE = 30.35f, HIGH = 12.2f;
    private static final int[] ON_BLACK = {0xFFFFFFFF, 0xFFDCE7F1, 0xFFB5CCE0, 0xFFF2A65A};
    private static final int[] ON_WHITE = {0xFF8FB0CE, 0xFF6A90B5, 0xFF48709A, 0xFFEC9A45};
    /** The shade, then the corners of one face. */
    private static final float[][] FACES = {
        {1, 0.1f, 9.4f, 0.1f, 2.34f, 1.5f, 3.74f, 1.5f, 9.4f},
        {0, 0.24f, 2.2f, 2.96f, 2.2f, 4.82f, 4.06f, 3.42f, 4.64f, 2.38f, 3.6f, 1.64f, 3.6f},
        {2, 4.9f, 4.25f, 4.9f, 5.06f, 2.96f, 7f, 1.7f, 7f, 1.7f, 5.6f, 2.7f, 5.6f, 3.46f, 4.84f},
        {2, 5.85f, 9.4f, 5.85f, 4.74f, 7.25f, 6.14f, 7.25f, 9.4f},
        {0, 5.99f, 4.6f, 7.25f, 4.6f, 7.25f, 5.86f},
        {3, 5.85f, 1.84f, 7.21f, 3.2f, 5.85f, 3.2f},
        {1, 8.2f, 7.46f, 8.2f, 4.74f, 9.6f, 6.14f, 9.6f, 6.88f, 10.64f, 7.92f, 10.06f, 9.32f},
        {0, 8.34f, 4.6f, 11.06f, 4.6f, 12.92f, 6.46f, 11.52f, 7.04f, 10.48f, 6f, 9.74f, 6f},
        {2, 13f, 6.65f, 13f, 10.4f, 11.6f, 10.4f, 11.6f, 9.4f, 10.25f, 9.4f, 10.83f, 8f, 11.6f, 8f, 11.6f, 7.23f},
        {1, 12.86f, 10.6f, 11.46f, 12f, 9.24f, 12f, 10.64f, 10.6f},
        {1, 13.95f, 7.46f, 13.95f, 4.74f, 15.25f, 6.04f, 15.25f, 7.69f, 15.85f, 8.29f, 15.77f, 9.28f},
        {0, 14.09f, 4.6f, 16.81f, 4.6f, 18.75f, 6.54f, 18.75f, 6.65f, 17.24f, 6.65f, 16.49f, 5.9f, 15.39f, 5.9f},
        {2, 15.45f, 6.85f, 18.75f, 6.85f, 18.75f, 7.55f, 15.45f, 7.55f},
        {2, 15.96f, 9.4f, 16.04f, 8.35f, 18.51f, 8.35f, 17.46f, 9.4f},
        {1, 20.35f, 5.39f, 21.34f, 6.38f, 21.1f, 6.62f, 21.1f, 7.38f, 21.64f, 7.92f, 21.06f, 9.32f, 19.7f, 7.96f, 19.7f, 6.04f},
        {0, 20.49f, 5.25f, 21.14f, 4.6f, 23.06f, 4.6f, 24.42f, 5.96f, 23.02f, 6.54f, 22.48f, 6f, 21.72f, 6f, 21.48f, 6.24f},
        {2, 24.5f, 6.15f, 24.5f, 7.96f, 23.06f, 9.4f, 21.25f, 9.4f, 21.83f, 8f, 22.48f, 8f, 23.1f, 7.38f, 23.1f, 6.73f},
        {1, 25.45f, 9.4f, 25.45f, 4.74f, 26.85f, 6.14f, 26.85f, 9.4f},
        {0, 25.59f, 4.6f, 28.31f, 4.6f, 30.17f, 6.46f, 28.77f, 7.04f, 27.73f, 6f, 26.99f, 6f},
        {2, 30.25f, 6.65f, 30.25f, 9.4f, 28.85f, 9.4f, 28.85f, 7.23f},
    };
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path[] faces = new Path[FACES.length];
    private final int[] shades;

    PigeonName(Context context, boolean dark) {
        super(context);
        shades = dark ? ON_BLACK : ON_WHITE;
        paint.setStyle(Paint.Style.FILL_AND_STROKE);
        paint.setStrokeWidth(0.2f);
        paint.setStrokeJoin(Paint.Join.ROUND);
        for (int i = 0; i < faces.length; i++) {
            Path path = faces[i] = new Path();
            path.moveTo(FACES[i][1], FACES[i][2]);
            for (int at = 3; at < FACES[i].length; at += 2) path.lineTo(FACES[i][at], FACES[i][at + 1]);
            path.close();
        }
        setContentDescription("Pigeon");
    }

    @Override protected void onDraw(Canvas canvas) {
        float scale = Math.min(getWidth() / WIDE, getHeight() / HIGH);
        canvas.save();
        canvas.translate((getWidth() - WIDE * scale) / 2, (getHeight() - HIGH * scale) / 2);
        canvas.scale(scale, scale);
        for (int i = 0; i < faces.length; i++) {
            paint.setColor(shades[(int) FACES[i][0]]);
            canvas.drawPath(faces[i], paint);
        }
        canvas.restore();
    }
}
