package org.messengpui.nativeapp;

import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;

/** "25m" at the bottom of an avatar, for someone who was active within the hour. Drawn over it as its foreground. */
final class AgoBadge extends Drawable {
    private static final int PILL = 0xffd9f2dd, INK = 0xff1b6b31;
    private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG), text = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final int ring;
    private final float density;
    private final boolean rtl;
    final String words;

    /** {@code ring} is the color behind the list. */
    AgoBadge(int minutes, int ring, float density, boolean rtl) {
        words = minutes + "m";
        this.ring = ring;
        this.density = density;
        this.rtl = rtl;
        text.setColor(INK);
        text.setTextSize(11 * density);
        text.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        text.setTextAlign(Paint.Align.CENTER);
    }

    @Override public void draw(Canvas canvas) {
        Rect box = getBounds();
        float border = 2 * density, height = 16 * density, width = text.measureText(words) + 10 * density;
        float left = rtl ? box.left + border : box.right - border - width, top = box.bottom - border - height;
        fill.setColor(ring);
        canvas.drawRoundRect(left - border, top - border, left + width + border, top + height + border, height, height, fill);
        fill.setColor(PILL);
        canvas.drawRoundRect(left, top, left + width, top + height, height, height, fill);
        canvas.drawText(words, left + width / 2, top + (height - text.ascent() - text.descent()) / 2, text);
    }

    @Override public void setAlpha(int alpha) { fill.setAlpha(alpha); text.setAlpha(alpha); }
    @Override public void setColorFilter(ColorFilter filter) { fill.setColorFilter(filter); text.setColorFilter(filter); }
    @Override @SuppressWarnings("deprecation") public int getOpacity() { return PixelFormat.TRANSLUCENT; }
}
