package org.messengpui.nativeapp;

import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;

/** The green dot on the bottom of an avatar, drawn over a view as its foreground. */
final class PresenceDot extends Drawable {
    static final int GREEN = 0xff31a24c;

    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final int ring;
    private final float radius, border;
    /** The avatar's size when it sits at the view's start edge, or 0 when the view is the avatar. */
    private final int avatar;
    private final boolean rtl;

    /** On a view that is the avatar. {@code ring} is the color behind the list. */
    PresenceDot(int ring, float density, boolean rtl) { this(ring, density, rtl, 0); }

    /** On a title whose avatar, {@code avatar} pixels wide, is centered at its start edge. */
    PresenceDot(int ring, float density, boolean rtl, int avatar) {
        this.ring = ring;
        this.avatar = avatar;
        this.rtl = rtl;
        float size = avatar == 0 ? 14 : 10;
        radius = size * density / 2;
        border = 2 * density;
    }

    @Override public void draw(Canvas canvas) {
        Rect box = getBounds();
        float inset = radius + border;
        float x, y;
        if (avatar == 0) {
            x = rtl ? box.left + inset : box.right - inset;
            y = box.bottom - inset;
        } else {
            x = rtl ? box.right - avatar + inset : box.left + avatar - inset;
            y = (box.top + box.bottom + avatar) / 2f - inset;
        }
        paint.setColor(ring);
        canvas.drawCircle(x, y, inset, paint);
        paint.setColor(GREEN);
        canvas.drawCircle(x, y, radius, paint);
    }

    @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); }
    @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
    @Override @SuppressWarnings("deprecation") public int getOpacity() { return PixelFormat.TRANSLUCENT; }
}
