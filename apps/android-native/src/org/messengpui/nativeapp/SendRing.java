package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.view.View;

/**
 * Over a picture on its way: how far it is, with a cross while it can be taken back. It asks for itself while it is
 * drawn, so nothing else has to tell it.
 */
final class SendRing extends View {
    static final int SIZE_DP = 48;
    /** A photo is mostly gone before this, and then shows none of it. */
    static final long QUIET_MS = 700;
    private static final int SCRIM = 0x99000000, INK = 0xffffffff, TRACK = 0x55ffffff;

    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final float dp;
    private final Path arrow = new Path();
    private NativeSendFlow.Waiting row;
    private boolean going;

    SendRing(Context context) {
        super(context);
        dp = context.getResources().getDisplayMetrics().density;
        setOnClickListener(view -> {
            NativeSendFlow.Waiting now = row;
            if (now != null && going && now.trip.stoppable()) now.trip.stop();
        });
    }

    /** {@code row} is a file on its way, a video that is not ({@code going} false: a play mark), or null for none. */
    void show(NativeSendFlow.Waiting row, boolean going) {
        this.row = row;
        this.going = going;
        setClickable(going);
        setImportantForAccessibility(going ? IMPORTANT_FOR_ACCESSIBILITY_YES : IMPORTANT_FOR_ACCESSIBILITY_NO);
        setVisibility(row == null ? GONE : VISIBLE);
        setContentDescription("Cancel sending");
        invalidate();
    }

    @Override protected void onDraw(Canvas canvas) {
        NativeSendFlow.Waiting now = row;
        if (now == null) return;
        if (!going) {
            float half = getWidth() / 2f, r = 22 * dp;
            paint.setStyle(Paint.Style.FILL);
            paint.setColor(SCRIM);
            canvas.drawCircle(half, half, r, paint);
            arrow.reset();
            arrow.moveTo(half - r * .3f, half - r * .5f);
            arrow.lineTo(half - r * .3f, half + r * .5f);
            arrow.lineTo(half + r * .55f, half);
            arrow.close();
            paint.setColor(INK);
            canvas.drawPath(arrow, paint);
            return;
        }
        long wait = now.sentAtMs + QUIET_MS - System.currentTimeMillis();
        if (wait > 0) { postInvalidateDelayed(Math.min(wait, QUIET_MS)); return; }
        float middle = getWidth() / 2f, part = now.trip.done(), radius = 18 * dp;
        paint.setStyle(Paint.Style.FILL);
        paint.setColor(SCRIM);
        canvas.drawCircle(middle, middle, 22 * dp, paint);
        paint.setStyle(Paint.Style.STROKE);
        paint.setStrokeCap(Paint.Cap.ROUND);
        paint.setStrokeWidth(3 * dp);
        paint.setColor(TRACK);
        canvas.drawCircle(middle, middle, radius, paint);
        paint.setColor(INK);
        boolean turns = part < 0, moves = turns && ValueAnimator.areAnimatorsEnabled();
        canvas.drawArc(middle - radius, middle - radius, middle + radius, middle + radius,
                moves ? System.currentTimeMillis() % 1000 * .36f - 90 : -90, turns ? 90 : Math.max(8, 360 * part), false, paint);
        if (now.trip.stoppable()) {
            float arm = 5 * dp;
            paint.setStrokeWidth(2 * dp);
            canvas.drawLine(middle - arm, middle - arm, middle + arm, middle + arm, paint);
            canvas.drawLine(middle - arm, middle + arm, middle + arm, middle - arm, paint);
        }
        postInvalidateDelayed(moves ? 16 : 200);
    }
}
