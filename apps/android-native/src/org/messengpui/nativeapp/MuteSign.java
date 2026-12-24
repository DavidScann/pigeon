package org.messengpui.nativeapp;

import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;

/** A bell crossed out, beside the name of a muted chat. Drawn here, on a grid of 24. */
final class MuteSign extends Drawable {
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path bell = new Path();

    MuteSign(int color, float density) {
        paint.setColor(color);
        paint.setStyle(Paint.Style.STROKE);
        paint.setStrokeCap(Paint.Cap.ROUND);
        paint.setStrokeJoin(Paint.Join.ROUND);
        paint.setStrokeWidth(2);
        bell.moveTo(5, 17.5f); bell.lineTo(19, 17.5f); bell.lineTo(17.5f, 15); bell.lineTo(17.5f, 10.5f);
        bell.quadTo(17, 5, 12, 5); bell.quadTo(7, 5, 6.5f, 10.5f); bell.lineTo(6.5f, 15); bell.close();
        bell.moveTo(10.5f, 20.5f); bell.lineTo(13.5f, 20.5f);
        bell.moveTo(4, 3.5f); bell.lineTo(20.5f, 20.5f);
        setBounds(0, 0, Math.round(16 * density), Math.round(16 * density));
    }

    @Override public void draw(Canvas canvas) {
        Rect b = getBounds();
        int save = canvas.save();
        float scale = Math.min(b.width(), b.height()) / 24f;
        canvas.translate(b.left, b.top);
        canvas.scale(scale, scale);
        canvas.drawPath(bell, paint);
        canvas.restoreToCount(save);
    }

    @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); invalidateSelf(); }
    @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); invalidateSelf(); }
    @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
}
