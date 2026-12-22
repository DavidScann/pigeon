package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.drawable.GradientDrawable;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.widget.TextView;

/**
 * The round button with a down arrow over the foot of a chat, with how many messages arrived since the
 * reader left the bottom when that is known. Only its circle takes presses; the corners of its square
 * pass to the message under them. Sizes are in dp, so large text cannot clip them.
 */
final class LatestButton extends TextView {
    /** The reference app's words. */
    static final String LABEL = "Scroll to latest message";
    static final int SIZE_DP = 48;
    private final Paint line = new Paint(Paint.ANTI_ALIAS_FLAG);

    LatestButton(Context context, Palette palette) {
        super(context);
        GradientDrawable circle = new GradientDrawable();
        circle.setShape(GradientDrawable.OVAL);
        circle.setColor(palette.surface);
        float density = context.getResources().getDisplayMetrics().density;
        circle.setStroke(Math.round(density), palette.divider);
        setBackground(circle);
        setElevation(3 * density);
        setTextColor(palette.ink);
        setTextSize(TypedValue.COMPLEX_UNIT_DIP, 14);
        line.setColor(palette.ink);
        line.setStrokeWidth(2.25f * density);
        line.setStrokeCap(Paint.Cap.ROUND);
        setGravity(Gravity.CENTER);
        setIncludeFontPadding(false);
        // Not a single line: that scrolls the text sideways, and the drawn arrow with it.
        setMaxLines(1);
        setFocusable(true);
        setVisibility(View.GONE);
        count(0);
    }

    /** {@code arrived} is 0 when nothing is known to have arrived. */
    void count(int arrived) {
        // Without a count the arrow is drawn, larger than its character would be.
        String text = arrived <= 0 ? "" : "↓ " + (arrived > 99 ? "99+" : String.valueOf(arrived));
        if (getContentDescription() != null && text.contentEquals(getText())) return;
        setText(text);
        setContentDescription(arrived <= 0 ? LABEL
                : LABEL + ", " + arrived + (arrived == 1 ? " new message" : " new messages"));
    }

    @Override protected void onDraw(Canvas canvas) {
        super.onDraw(canvas);
        if (getText().length() != 0) return;
        float unit = getWidth() / (float) SIZE_DP, x = getWidth() / 2f, y = getHeight() / 2f, tip = y + 7 * unit;
        canvas.drawLine(x, y - 7 * unit, x, tip, line);
        canvas.drawLine(x - 6 * unit, y + unit, x, tip, line);
        canvas.drawLine(x + 6 * unit, y + unit, x, tip, line);
    }

    static boolean inCircle(float x, float y, int width, int height) {
        float radius = Math.min(width, height) / 2f, across = x - width / 2f, down = y - height / 2f;
        return across * across + down * down <= radius * radius;
    }

    @Override public boolean onTouchEvent(MotionEvent event) {
        if (event.getActionMasked() == MotionEvent.ACTION_DOWN
                && !inCircle(event.getX(), event.getY(), getWidth(), getHeight())) return false;
        return super.onTouchEvent(event);
    }

    @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
}
