package org.messengpui.nativeapp;

import android.view.MotionEvent;
import android.view.View;

/** A key that acts when it goes down and again and again while it is held, as a keyboard's delete key does. */
final class HeldKey {
    static final int FIRST_MS = 400, NEXT_MS = 60;

    private HeldKey() {}

    static void repeat(View key, Runnable act) {
        Runnable[] again = new Runnable[1];
        again[0] = () -> {
            act.run();
            key.postDelayed(again[0], NEXT_MS);
        };
        key.setOnTouchListener((view, event) -> {
            int action = event.getActionMasked();
            if (action == MotionEvent.ACTION_DOWN) {
                view.setPressed(true);
                act.run();
                view.postDelayed(again[0], FIRST_MS);
            } else if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
                view.setPressed(false);
                view.removeCallbacks(again[0]);
            }
            return true;
        });
    }
}
