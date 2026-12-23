package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Rect;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.accessibility.AccessibilityNodeInfo;

/** One square of the gallery grid. It draws itself, so showing another item allocates nothing. */
final class GalleryCell extends View {
    private static final String[] NUMBERS = {"", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10"};

    private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG), text = new Paint(Paint.ANTI_ALIAS_FLAG),
            picture = new Paint(Paint.FILTER_BITMAP_FLAG);
    private final Rect from = new Rect(), to = new Rect();
    private final int empty, accent;
    private final float density;

    GalleryModel.Item item;
    int order;
    private Bitmap thumbnail;
    private GalleryModel.Item touched;
    private float downX, downY;
    private final int slop;
    /** The thumbnail being made for {@link #item}, or null. */
    Runnable loading;
    android.os.CancellationSignal cancel;

    GalleryCell(Context context, Palette palette) {
        super(context);
        empty = palette.surface;
        accent = palette.outgoing;
        density = context.getResources().getDisplayMetrics().density;
        // In sp, so it grows with the person's text size.
        text.setTextSize(13 * context.getResources().getDisplayMetrics().scaledDensity);
        slop = ViewConfiguration.get(context).getScaledTouchSlop();
        setFocusable(true);
    }

    /**
     * Lifting a finger is a tap only where it came down, on the picture it came down on. The grid takes a drag
     * over by itself, except when a page arrives in the middle of it and lays the cells out again.
     */
    @Override public boolean onTouchEvent(MotionEvent event) {
        int action = event.getActionMasked();
        if (action == MotionEvent.ACTION_DOWN) {
            touched = item;
            downX = event.getRawX();
            downY = event.getRawY();
        } else if (action == MotionEvent.ACTION_UP && (item != touched
                || Math.abs(event.getRawX() - downX) > slop || Math.abs(event.getRawY() - downY) > slop)) {
            event.setAction(MotionEvent.ACTION_CANCEL);
        }
        return super.onTouchEvent(event);
    }

    @Override public CharSequence getAccessibilityClassName() { return "android.widget.CheckBox"; }

    void show(GalleryModel.Item next, int number) {
        if (item != next || order != number) invalidate();
        item = next;
        order = number;
    }

    void picture(Bitmap next) {
        if (thumbnail != next) invalidate();
        thumbnail = next;
    }

    boolean pictured() { return thumbnail != null; }

    @Override protected void onMeasure(int width, int height) {
        int side = MeasureSpec.getSize(width);
        setMeasuredDimension(side, side);
    }

    @Override protected void onDraw(Canvas canvas) {
        int width = getWidth(), height = getHeight();
        fill.setColor(empty);
        canvas.drawRect(0, 0, width, height, fill);
        if (thumbnail != null) {
            int side = Math.min(thumbnail.getWidth(), thumbnail.getHeight());
            int left = (thumbnail.getWidth() - side) / 2, top = (thumbnail.getHeight() - side) / 2;
            from.set(left, top, left + side, top + side);
            to.set(0, 0, width, height);
            canvas.drawBitmap(thumbnail, from, to, picture);
        }
        if (item == null) return;
        boolean mirrored = getLayoutDirection() == LAYOUT_DIRECTION_RTL;
        float pad = 4 * density, line = text.descent() - text.ascent();
        if (item.video) {
            String length = item.length;
            if (length.isEmpty()) length = "\u25b6";
            float wide = text.measureText(length) + 2 * pad;
            float left = mirrored ? width - pad - wide : pad;
            fill.setColor(0xaa000000);
            canvas.drawRect(left, height - pad - line, left + wide, height - pad, fill);
            text.setColor(0xffffffff);
            canvas.drawText(length, left + pad, height - pad - text.descent(), text);
        }
        float radius = line / 2 + pad / 2;
        float x = mirrored ? pad + radius : width - pad - radius, y = pad + radius;
        if (order > 0) {
            fill.setColor(0x44000000);
            canvas.drawRect(0, 0, width, height, fill);
            fill.setColor(accent);
            canvas.drawCircle(x, y, radius, fill);
            text.setColor(0xffffffff);
            String number = order < NUMBERS.length ? NUMBERS[order] : "";
            canvas.drawText(number, x - text.measureText(number) / 2, y - (text.ascent() + text.descent()) / 2, text);
        } else {
            fill.setColor(0x66000000);
            canvas.drawCircle(x, y, radius, fill);
        }
    }

    @Override public void onInitializeAccessibilityNodeInfo(AccessibilityNodeInfo info) {
        super.onInitializeAccessibilityNodeInfo(info);
        if (item == null) return;
        info.setContentDescription(GalleryModel.spoken(item, order));
        info.setCheckable(true);
        info.setChecked(order > 0);
        info.addAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_CLICK);
        info.setClickable(true);
    }
}
