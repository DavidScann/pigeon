package org.messengpui.nativeapp;

import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;
import android.widget.TextView;

/** A letter on a colored circle, for a chat or person without a picture. */
final class InitialDrawable extends Drawable {
    final int color;
    final String letter;
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);

    InitialDrawable(int color, String letter) {
        this.color = color;
        this.letter = letter;
        paint.setTextAlign(Paint.Align.CENTER);
    }

    /** Fills a row's circle, with the same color and letter as in the chat list. A picture goes over it. */
    static void fill(TextView circle, String id, String name) {
        circle.setText("");
        circle.setBackground(new InitialDrawable(NativeInboxAdapter.avatarColor(id), NativeInboxAdapter.initial(name.trim())));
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
