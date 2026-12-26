package org.messengpui.nativeapp;

import android.content.Context;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.ViewTreeObserver;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ListView;

/**
 * A list with what stands over it. Over the chat list that goes up and away with the rows, as if it were the first
 * of them; elsewhere it stays. The rows only leave room for it, so their positions are the same either way.
 */
final class ListStage extends FrameLayout {
    private final Head head;
    private final View area;
    private final ListView rows;
    interface Place {
        /** Whether the next layout puts the rows somewhere else. */
        boolean moves();
        /** Has the next layout put this row so far under the padding, as it is by then. */
        void put(int row, int top);
    }

    private final Place rowsAt;
    /** {@code floated} is what the last measuring had. */
    private boolean floats, floated;
    private final ViewTreeObserver.OnPreDrawListener place = this::place;
    /** What lies over the first row, and its distance from there. */
    private View sign;
    private int under;

    /** {@code area} holds {@code rows}, or is them. */
    ListStage(Context context, View area, ListView rows, Place rowsAt) {
        super(context);
        this.area = area;
        this.rows = rows;
        this.rowsAt = rowsAt;
        head = new Head(context);
        addView(area, new LayoutParams(-1, -1));
        addView(head, new LayoutParams(-1, -2));
    }

    /** What stands over the rows, one under the other. */
    LinearLayout head() { return head; }

    /** Whether it goes with the rows. */
    void floats(boolean value) {
        if (floats == value) return;
        floats = value;
        requestLayout();
    }

    /** A view in the area that keeps its distance to the first row, as at the top. */
    void overRows(View view) {
        sign = view;
        under = ((MarginLayoutParams) view.getLayoutParams()).topMargin;
    }

    private boolean place() {
        head.setTranslationY(-gone());
        return true;
    }

    /** How much of it has gone over the edge. */
    private int gone() {
        if (!floats || rows.getChildCount() == 0) return 0;
        int height = head.getHeight();
        return rows.getFirstVisiblePosition() > 0 ? height
                : Math.max(0, Math.min(height, rows.getListPaddingTop() - rows.getChildAt(0).getTop()));
    }

    @Override protected void onMeasure(int width, int height) {
        measureChildWithMargins(head, width, 0, height, 0);
        int room = head.getMeasuredHeight(), inside = floats ? room : 0;
        ((LayoutParams) area.getLayoutParams()).topMargin = room - inside;
        int before = rows.getPaddingTop();
        if (before != inside) {
            View first = rows.getChildAt(0);
            int row = rows.getFirstVisiblePosition(), from = first == null ? 0 : first.getTop() - rows.getListPaddingTop();
            rows.setPadding(rows.getPaddingLeft(), inside, rows.getPaddingRight(), rows.getPaddingBottom());
            // At the top it stays at the top. Elsewhere the rows stand still on the screen.
            if (first != null && !rowsAt.moves() && (floated != floats || row == 0 && from == 0)) rowsAt.put(row, from);
        }
        floated = floats;
        if (sign != null) ((MarginLayoutParams) sign.getLayoutParams()).topMargin = inside + under;
        super.onMeasure(width, height);
    }

    @Override protected void onAttachedToWindow() {
        super.onAttachedToWindow();
        getViewTreeObserver().addOnPreDrawListener(place);
    }

    @Override protected void onDetachedFromWindow() {
        getViewTreeObserver().removeOnPreDrawListener(place);
        super.onDetachedFromWindow();
    }

    /** A finger that moves up or down on it moves the rows. */
    private final class Head extends LinearLayout {
        private float downX, downY;
        private boolean moving;

        Head(Context context) {
            super(context);
            setOrientation(VERTICAL);
        }

        @Override public boolean onInterceptTouchEvent(MotionEvent event) {
            if (event.getActionMasked() == MotionEvent.ACTION_DOWN) {
                downX = event.getRawX();
                downY = event.getRawY();
                moving = false;
                return false;
            }
            return event.getActionMasked() == MotionEvent.ACTION_MOVE && starts(event);
        }

        private boolean starts(MotionEvent event) {
            if (!floats || rows.getVisibility() != VISIBLE) return false;
            float across = Math.abs(event.getRawX() - downX), along = Math.abs(event.getRawY() - downY);
            if (along <= ViewConfiguration.get(getContext()).getScaledTouchSlop() || along <= across) return false;
            moving = true;
            hand(event, MotionEvent.ACTION_DOWN, downX, downY);
            return true;
        }

        @Override public boolean onTouchEvent(MotionEvent event) {
            if (!floats) return super.onTouchEvent(event);
            int action = event.getActionMasked();
            if (!moving && (action != MotionEvent.ACTION_MOVE || !starts(event))) return true;
            hand(event, action, event.getRawX(), event.getRawY());
            if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) moving = false;
            return true;
        }

        /** By where it is on the screen: this view moves under the finger. */
        private void hand(MotionEvent event, int action, float x, float y) {
            if (action != MotionEvent.ACTION_DOWN && action != MotionEvent.ACTION_MOVE && action != MotionEvent.ACTION_UP
                    && action != MotionEvent.ACTION_CANCEL) return;
            int[] at = new int[2];
            area.getLocationOnScreen(at);
            MotionEvent told = MotionEvent.obtain(event.getDownTime(), event.getEventTime(), action, x - at[0], y - at[1], 0);
            try { area.dispatchTouchEvent(told); } finally { told.recycle(); }
        }
    }
}
