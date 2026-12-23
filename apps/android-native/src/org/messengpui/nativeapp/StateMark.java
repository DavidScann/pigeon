package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.view.View;

/**
 * The small circle beside one of our messages: an empty ring while sending, a ring with a check once
 * sent, a filled circle with a check once delivered. Drawn in the chat's color, at a size in dp that
 * large text does not change. It says nothing to TalkBack; the row's own words do. A check is not
 * mirrored right to left.
 */
final class StateMark extends View {
    static final int SENDING = 0, SENT = 1, DELIVERED = 2;
    static final int SIZE_DP = 14;
    private final Paint ring = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint check = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final float stroke;
    private int state = SENDING, color, ground;

    StateMark(Context context) {
        super(context);
        stroke = 1.5f * context.getResources().getDisplayMetrics().density;
        ring.setStyle(Paint.Style.STROKE);
        ring.setStrokeWidth(stroke);
        check.setStrokeWidth(stroke);
        check.setStrokeCap(Paint.Cap.ROUND);
        setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
    }

    /** {@code ground} is the chat behind, which the check of a filled circle is drawn in. */
    void show(int state, int color, int ground) {
        this.state = state;
        this.color = color;
        this.ground = ground;
        ring.setColor(color);
        fill.setColor(color);
        check.setColor(state == DELIVERED ? ground : color);
        invalidate();
    }

    int state() { return state; }
    int color() { return color; }

    @Override protected void onDraw(Canvas canvas) {
        float size = getWidth(), middle = size / 2f;
        if (state == DELIVERED) canvas.drawCircle(middle, middle, middle, fill);
        else canvas.drawCircle(middle, middle, middle - stroke / 2, ring);
        if (state == SENDING) return;
        canvas.drawLine(size * .29f, size * .52f, size * .44f, size * .67f, check);
        canvas.drawLine(size * .44f, size * .67f, size * .72f, size * .36f, check);
    }
}
