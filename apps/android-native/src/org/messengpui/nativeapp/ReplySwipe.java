package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.view.HapticFeedbackConstants;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewParent;

/**
 * The sideways drag that answers a message, for a bubble's row and for a tile of a photo grid. Whichever way
 * the finger has gone further once it moved at all decides between it and scrolling; from then on only sideways
 * counts, so that a finger's natural arc neither stops the drag nor scrolls the chat.
 */
final class ReplySwipe {
    /** What an event was for. */
    enum Turn {
        /** Not ours: the row handles it as if there were no swipe. */
        PASS,
        /** Just became ours: whatever the row's parts began is cancelled. */
        CLAIM,
        /** Ours. */
        DRAG,
        /** The finger let go far enough out. */
        REPLY,
        /** A drag of ours ended without a reply. */
        END
    }

    /** Moves the message; the offset is in pixels, to the right. */
    interface Slider { void slide(float offset); }

    private static final int SLOP_DP = 8, BACK_DP = 14, TRIGGER_DP = 44, FAR_DP = 72;
    /** After this a finger at rest is a long press. */
    private static final int REST_MS = 400;
    private static final int RETURN_MS = 160;

    private final View row;
    private final Slider slider;
    private final float density;
    private boolean armed, dragging, past;
    private float startX, startY, offset;
    private int direction;
    private ValueAnimator returning;

    ReplySwipe(View row, float density, Slider slider) {
        this.row = row;
        this.density = density;
        this.slider = slider;
    }

    /** A finger went down on something that can be answered. {@code own} messages are dragged the other way. */
    void arm(MotionEvent down, boolean own) {
        reset();
        armed = true;
        startX = down.getX();
        startY = down.getY();
        direction = own ? -1 : 1;
        if (row.getLayoutDirection() == View.LAYOUT_DIRECTION_RTL) direction = -direction;
        // The list would take a slanted first movement before this had seen it. It gets it back below.
        hold(true);
    }

    boolean armed() { return armed; }

    /** Ends everything at once, for a row that shows something else now. */
    void reset() {
        if (returning != null) returning.cancel();
        returning = null;
        if (armed) hold(false);
        armed = dragging = past = false;
        if (offset != 0) move(0);
    }

    /** One event after {@link #arm}. {@code valid} is false once the message or the chat is not the same. */
    Turn turn(MotionEvent event, boolean valid) {
        if (!armed) return Turn.PASS;
        int action = event.getActionMasked();
        if (!valid || action == MotionEvent.ACTION_CANCEL || event.getPointerCount() != 1
                || !dragging && event.getEventTime() - event.getDownTime() > REST_MS) return end();
        float along = (event.getX() - startX) * direction;
        if (dragging && action == MotionEvent.ACTION_UP) {
            boolean reply = along >= TRIGGER_DP * density;
            end();
            return reply ? Turn.REPLY : Turn.END;
        }
        if (dragging) {
            follow(along);
            return Turn.DRAG;
        }
        if (action == MotionEvent.ACTION_UP) return end();
        float across = Math.abs(event.getY() - startY);
        if (along < -BACK_DP * density || across > SLOP_DP * density && across >= along) return end();
        if (along < SLOP_DP * density || along <= across) return Turn.PASS;
        dragging = true;
        follow(along);
        return Turn.CLAIM;
    }

    private Turn end() {
        boolean ours = dragging;
        hold(false);
        armed = dragging = past = false;
        back();
        return ours ? Turn.END : Turn.PASS;
    }

    private void follow(float along) {
        move(direction * Math.max(0, Math.min(FAR_DP * density, along)));
        boolean now = along >= TRIGGER_DP * density;
        // Felt where letting go starts to mean a reply.
        if (now && !past) row.performHapticFeedback(android.os.Build.VERSION.SDK_INT >= 34
                ? HapticFeedbackConstants.GESTURE_THRESHOLD_ACTIVATE : HapticFeedbackConstants.VIRTUAL_KEY);
        past = now;
    }

    private void move(float to) {
        offset = to;
        slider.slide(to);
    }

    private void back() {
        if (offset == 0) return;
        if (!ValueAnimator.areAnimatorsEnabled()) {
            move(0);
            return;
        }
        final float from = offset;
        ValueAnimator animator = ValueAnimator.ofFloat(1, 0).setDuration(RETURN_MS);
        returning = animator;
        animator.addUpdateListener(step -> {
            if (returning == animator) move(from * (Float) step.getAnimatedValue());
        });
        animator.start();
    }

    private void hold(boolean held) {
        ViewParent parent = row.getParent();
        if (parent != null) parent.requestDisallowInterceptTouchEvent(held);
    }
}
