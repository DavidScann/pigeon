package org.messengpui.nativeapp;

import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;

/** The words a sticker's place shows while Data saver holds its picture back. */
final class LoadMark extends Drawable {
    static final String WORDS = "Tap to load";
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);

    LoadMark(int color, float size) {
        paint.setColor(color);
        paint.setTextSize(size);
        paint.setTextAlign(Paint.Align.CENTER);
    }

    @Override public void draw(Canvas canvas) {
        Rect box = getBounds();
        canvas.drawText(WORDS, box.exactCenterX(), box.exactCenterY(), paint);
    }

    @Override public void setAlpha(int value) { paint.setAlpha(value); }
    @Override public void setColorFilter(ColorFilter value) { paint.setColorFilter(value); }
    @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
}
