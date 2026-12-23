package org.messengpui.nativeapp;

import android.content.Context;
import android.os.Bundle;
import android.view.MotionEvent;
import android.view.View;
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.LinearLayout;

/**
 * A chat row of the list that can be dragged toward its start to open the actions a long press has. A swipe
 * only opens them; nothing is changed by it. Vertical movement is left to the list, and a press that starts
 * beside either screen edge is left to the system's back gesture. An implementation choice.
 */
final class SwipeRow extends LinearLayout {
    /** What TalkBack can do with a row without swiping, and the menu item each one stands for. */
    enum Act {
        MUTE(ChatDetails.Id.MUTE, null), MARK(ChatDetails.Id.MARK, null),
        ARCHIVE(ChatDetails.Id.ARCHIVE, ChatManageFlow.Option.ARCHIVE),
        UNARCHIVE(ChatDetails.Id.ARCHIVE, ChatManageFlow.Option.UNARCHIVE),
        DELETE(ChatDetails.Id.DELETE, ChatManageFlow.Option.DELETE);

        final ChatDetails.Id item;
        /** The account-wide option the item must be, or null where the item's ID says enough. */
        final ChatManageFlow.Option option;

        Act(ChatDetails.Id item, ChatManageFlow.Option option) {
            this.item = item;
            this.option = option;
        }
    }

    /** Custom accessibility action IDs, kept clear of the framework's own. */
    static final int FIRST_ACTION = 0x7f5a0001;
    /** Wider than the back gesture area at its widest setting. */
    static final int EDGE_DP = 40;
    /** A press held longer than this is the list's long press, not a swipe. */
    private static final long CLAIM_MS = 320;

    private final float density;
    private Runnable menu;
    private java.util.function.Consumer<Act> act;
    private String[] labels = new String[0];
    private Act[] acts = new Act[0];
    private float startX, startY, direction;
    private boolean armed, dragging;

    SwipeRow(Context context, float density) {
        super(context);
        this.density = density;
    }

    /**
     * Rows are recycled, so each bind drops whatever drag was under way. {@code menu} is null where a row has
     * no actions.
     */
    void bind(Runnable menu, java.util.function.Consumer<Act> act, Act[] acts, String[] labels) {
        reset();
        this.menu = menu;
        this.act = act;
        this.acts = acts;
        this.labels = labels;
    }

    private int dp(float value) { return Math.round(value * density); }

    private void reset() {
        if (dragging) slide(0);
        armed = dragging = false;
    }

    /** The contents move and the row stays, so that a finger's place keeps meaning the same. */
    private void slide(float offset) {
        for (int i = 0; i < getChildCount(); i++) getChildAt(i).setTranslationX(offset);
    }

    @Override public boolean dispatchTouchEvent(MotionEvent event) {
        int action = event.getActionMasked();
        if (action == MotionEvent.ACTION_DOWN) {
            reset();
            startX = event.getX();
            startY = event.getY();
            armed = menu != null && startX >= dp(EDGE_DP) && startX < getWidth() - dp(EDGE_DP);
            direction = getLayoutDirection() == View.LAYOUT_DIRECTION_RTL ? 1 : -1;
            return super.dispatchTouchEvent(event);
        }
        if (!armed) return super.dispatchTouchEvent(event);
        boolean consumed = dragging;
        if (action == MotionEvent.ACTION_CANCEL || event.getPointerCount() != 1
                || !dragging && event.getEventTime() - event.getDownTime() > CLAIM_MS) {
            reset();
            return consumed || super.dispatchTouchEvent(event);
        }
        float distance = (event.getX() - startX) * direction;
        float vertical = Math.abs(event.getY() - startY);
        if (!dragging && action == MotionEvent.ACTION_MOVE) {
            if (distance < -dp(8) || vertical > dp(8) && distance < 2 * vertical) {
                reset();
            } else if (distance >= dp(12) && distance >= 2 * vertical) {
                // The press, its long press and its ripple end here.
                MotionEvent cancel = MotionEvent.obtain(event);
                cancel.setAction(MotionEvent.ACTION_CANCEL);
                try { super.dispatchTouchEvent(cancel); } finally { cancel.recycle(); }
                dragging = true;
                if (getParent() != null) getParent().requestDisallowInterceptTouchEvent(true);
            }
        }
        if (action == MotionEvent.ACTION_UP) {
            boolean open = dragging && distance >= dp(72) && distance >= 2 * vertical;
            Runnable run = menu;
            reset();
            if (open) run.run();
            return consumed || super.dispatchTouchEvent(event);
        }
        if (!dragging) return super.dispatchTouchEvent(event);
        slide(direction * Math.max(0, Math.min(dp(96), distance)));
        return true;
    }

    @Override public void onInitializeAccessibilityNodeInfo(AccessibilityNodeInfo info) {
        super.onInitializeAccessibilityNodeInfo(info);
        for (int i = 0; i < labels.length; i++) {
            info.addAction(new AccessibilityNodeInfo.AccessibilityAction(FIRST_ACTION + i, labels[i]));
        }
    }

    @Override public boolean performAccessibilityAction(int id, Bundle arguments) {
        int index = id - FIRST_ACTION;
        if (index < 0 || index >= acts.length) return super.performAccessibilityAction(id, arguments);
        act.accept(acts[index]);
        return true;
    }
}
