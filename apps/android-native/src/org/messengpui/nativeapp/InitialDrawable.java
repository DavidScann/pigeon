package org.messengpui.nativeapp;

import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;

/** A letter on a colored circle, for the header of a chat that has no picture. */
final class InitialDrawable extends Drawable {
    final int color;
    final String letter;
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);

    InitialDrawable(int color, String letter) {
        this.color = color;
        this.letter = letter;
        paint.setTextAlign(Paint.Align.CENTER);
    }

    @Override public void draw(Canvas canvas) {
        Rect bounds = getBounds();
        float radius = Math.min(bounds.width(), bounds.height()) / 2f;
        paint.setColor(color);
        canvas.drawCircle(bounds.exactCenterX(), bounds.exactCenterY(), radius, paint);
        paint.setColor(0xffffffff);
        // The list draws the same initial at this share of its circle.
        paint.setTextSize(radius * 0.8f);
        canvas.drawText(letter, bounds.exactCenterX(), bounds.exactCenterY() - (paint.ascent() + paint.descent()) / 2, paint);
    }

    @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); }
    @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
    @Override @SuppressWarnings("deprecation") public int getOpacity() { return PixelFormat.TRANSLUCENT; }
}
