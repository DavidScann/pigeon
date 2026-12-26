package org.messengpui.nativeapp;

import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;

/** A slip of paper with a folded corner and a tail that points at who wrote it, below it or above. Its padding keeps what is on it clear of both. */
final class NotePaper extends Drawable {
    private static final int ROUND = 18, FOLD = 18, TAIL = 10, AROUND = 8;

    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path sheet = new Path(), fold = new Path();
    private final Palette palette;
    private final float density;
    private int tint;
    private boolean under;

    NotePaper(Palette palette, float density, int tint) {
        this.palette = palette;
        this.density = density;
        this.tint = tint;
    }

    void tint(int color) {
        tint = color;
        invalidateSelf();
    }

    /** Whether it lies under who wrote it. Its padding is another one then. */
    void under(boolean below) {
        under = below;
        onBoundsChange(getBounds());
        invalidateSelf();
    }

    private float dp(float n) { return n * density; }

    @Override public boolean getPadding(Rect into) {
        int side = Math.round(dp(AROUND + 16)), end = Math.round(dp(AROUND + 12)), tail = Math.round(dp(TAIL));
        into.set(side, under ? end + tail : end, side, under ? end : end + tail);
        return true;
    }

    @Override protected void onBoundsChange(Rect bounds) {
        float left = bounds.left + dp(AROUND), top = bounds.top + dp(under ? AROUND + TAIL : AROUND), right = bounds.right - dp(AROUND),
                bottom = bounds.bottom - dp(under ? AROUND : AROUND + TAIL), round = 2 * dp(ROUND), middle = bounds.exactCenterX();
        sheet.rewind();
        sheet.arcTo(left, top, left + round, top + round, 180, 90, true);
        // Straight edges and one point, as it is folded and not blown.
        if (under) {
            sheet.lineTo(middle - dp(8), top);
            sheet.lineTo(middle - dp(2), top - dp(TAIL));
            sheet.lineTo(middle + dp(10), top);
        }
        sheet.lineTo(right - dp(FOLD), top);
        sheet.lineTo(right, top + dp(FOLD));
        sheet.arcTo(right - round, bottom - round, right, bottom, 0, 90, false);
        if (!under) {
            sheet.lineTo(middle + dp(10), bottom);
            sheet.lineTo(middle - dp(2), bottom + dp(TAIL));
            sheet.lineTo(middle - dp(8), bottom);
        }
        sheet.arcTo(left, bottom - round, left + round, bottom, 90, 90, false);
        sheet.close();
        fold.rewind();
        fold.moveTo(right - dp(FOLD), top);
        fold.lineTo(right - dp(FOLD), top + dp(FOLD));
        fold.lineTo(right, top + dp(FOLD));
        fold.close();
    }

    @Override public void draw(Canvas canvas) {
        paint.setColor(palette.dark ? palette.surface : palette.background);
        paint.setShadowLayer(dp(5), 0, dp(2), palette.dark ? 0x80000000 : 0x38000000);
        canvas.drawPath(sheet, paint);
        paint.clearShadowLayer();
        paint.setColor(Color.argb(palette.dark ? 150 : 110, Color.red(tint), Color.green(tint), Color.blue(tint)));
        canvas.drawPath(fold, paint);
    }

    @Override public void setAlpha(int alpha) {}
    @Override public void setColorFilter(ColorFilter filter) {}
    @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
}
