package android.view;

import android.content.Context;

/** Tells a tap from a drag, and nothing else. */
public class GestureDetector {
    public interface OnGestureListener {}

    public static class SimpleOnGestureListener implements OnGestureListener {
        public boolean onSingleTapUp(MotionEvent event) { return false; }
    }

    private final SimpleOnGestureListener listener;
    private boolean still;

    public GestureDetector(Context context, OnGestureListener listener) {
        this.listener = (SimpleOnGestureListener) listener;
    }

    public boolean onTouchEvent(MotionEvent event) {
        if (event.getActionMasked() == MotionEvent.ACTION_DOWN) still = true;
        else if (event.getActionMasked() == MotionEvent.ACTION_MOVE) still = false;
        else if (event.getActionMasked() == MotionEvent.ACTION_UP && still) return listener.onSingleTapUp(event);
        return false;
    }
}
