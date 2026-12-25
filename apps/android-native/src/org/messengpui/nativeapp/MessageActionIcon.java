package org.messengpui.nativeapp;

import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;
import android.view.View;

/** The simple line drawings over the labels of a held message's actions. Drawn here, on a grid of 24. */
final class MessageActionIcon extends Drawable {
    private final MessageActions.Action action;
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path path = new Path();
    private boolean rtl;

    /** {@code action} null draws the three dots of More. */
    MessageActionIcon(MessageActions.Action action, int color, int size) {
        this.action = action;
        paint.setColor(color);
        paint.setStrokeCap(Paint.Cap.ROUND);
        paint.setStrokeJoin(Paint.Join.ROUND);
        paint.setStrokeWidth(2);
        build();
        setBounds(0, 0, size, size);
    }

    /** Mirrors the arrows for a right-to-left screen. */
    MessageActionIcon mirrored(boolean value) {
        rtl = value;
        return this;
    }

    private void build() {
        if (action == null) return;
        switch (action) {
            case REPLY:
            case FORWARD:
                // An arrow curving back; Forward is the same one turned the other way.
                path.moveTo(9.5f, 5); path.lineTo(3.5f, 11); path.lineTo(9.5f, 17);
                path.moveTo(3.5f, 11); path.lineTo(13, 11);
                path.quadTo(20.5f, 11, 20.5f, 19);
                break;
            case EDIT:
                path.moveTo(4, 20); path.lineTo(5, 15.5f); path.lineTo(15.5f, 5);
                path.lineTo(19, 8.5f); path.lineTo(8.5f, 19); path.close();
                path.moveTo(13.5f, 7); path.lineTo(17, 10.5f);
                break;
            case UNSEND:
                path.moveTo(8, 8); path.lineTo(16, 16);
                path.moveTo(16, 8); path.lineTo(8, 16);
                break;
            case SHARE:
                path.moveTo(12, 15); path.lineTo(12, 4);
                path.moveTo(8, 8); path.lineTo(12, 4); path.lineTo(16, 8);
                path.moveTo(7, 11); path.lineTo(5, 11); path.lineTo(5, 20);
                path.lineTo(19, 20); path.lineTo(19, 11); path.lineTo(17, 11);
                break;
            case COPY_LINK:
                path.moveTo(10, 14); path.lineTo(14, 10);
                path.moveTo(9, 10); path.lineTo(6.5f, 12.5f);
                path.quadTo(4, 15.5f, 6.5f, 17.5f);
                path.quadTo(8.5f, 20, 11.5f, 17.5f); path.lineTo(13, 16);
                path.moveTo(11, 8); path.lineTo(12.5f, 6.5f);
                path.quadTo(15.5f, 4, 17.5f, 6.5f);
                path.quadTo(20, 9, 17.5f, 11.5f); path.lineTo(15, 14);
                break;
            case PIN:
            case UNPIN:
                // A pushpin: its head, the flange under it and the point.
                path.moveTo(9, 4); path.lineTo(15, 4); path.lineTo(14, 10);
                path.lineTo(17.5f, 14); path.lineTo(6.5f, 14); path.lineTo(10, 10); path.close();
                path.moveTo(12, 14); path.lineTo(12, 20.5f);
                if (action == MessageActions.Action.UNPIN) { path.moveTo(4.5f, 4.5f); path.lineTo(19.5f, 19.5f); }
                break;
            case REMIND:
                path.moveTo(12, 7); path.lineTo(12, 12); path.lineTo(15.5f, 14);
                break;
            case BUMP:
                // Brought up: an arrow to a line at the top.
                path.moveTo(5, 4); path.lineTo(19, 4);
                path.moveTo(12, 20); path.lineTo(12, 8.5f);
                path.moveTo(6.5f, 14); path.lineTo(12, 8.5f); path.lineTo(17.5f, 14);
                break;
            case REMOVE_FOR_YOU:
            case REMOVE_FROM_DEVICE:
                path.moveTo(4.5f, 6.5f); path.lineTo(19.5f, 6.5f);
                path.moveTo(9.5f, 6.5f); path.lineTo(9.5f, 4); path.lineTo(14.5f, 4); path.lineTo(14.5f, 6.5f);
                path.moveTo(6.5f, 6.5f); path.lineTo(7.5f, 20); path.lineTo(16.5f, 20); path.lineTo(17.5f, 6.5f);
                break;
            default:
                break;
        }
    }

    @Override public void draw(Canvas canvas) {
        Rect b = getBounds();
        int save = canvas.save();
        float scale = Math.min(b.width(), b.height()) / 24f;
        canvas.translate(b.left, b.top);
        canvas.scale(scale, scale);
        if (rtl && (action == MessageActions.Action.REPLY || action == MessageActions.Action.FORWARD)) {
            canvas.scale(-1, 1, 12, 12);
        }
        if (action == MessageActions.Action.FORWARD) canvas.scale(-1, 1, 12, 12);
        paint.setStyle(Paint.Style.STROKE);
        if (action == null) {
            paint.setStyle(Paint.Style.FILL);
            for (int x = 5; x <= 19; x += 7) canvas.drawCircle(x, 12, 2.1f, paint);
        } else if (action == MessageActions.Action.COPY) {
            canvas.drawRoundRect(8, 8, 20, 20, 2.5f, 2.5f, paint);
            canvas.drawLine(4, 15, 4, 5, paint);
            canvas.drawLine(5, 4, 15, 4, paint);
        } else {
            if (action == MessageActions.Action.UNSEND || action == MessageActions.Action.REMIND)
                canvas.drawCircle(12, 12, 9.5f, paint);
            canvas.drawPath(path, paint);
        }
        canvas.restoreToCount(save);
    }

    @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); invalidateSelf(); }
    @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); invalidateSelf(); }
    @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
}
