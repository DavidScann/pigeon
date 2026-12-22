package org.messengpui.nativeapp;

import android.os.Build;
import android.view.View;
import android.view.WindowInsets;

/**
 * How high the keyboard is, read from the window's insets. The screens resize for the keyboard, so the inset is
 * there once it has taken its place. Below API 30 it is what the bottom inset has beyond the navigation bar.
 */
final class ComposerKeyboard {
    private ComposerKeyboard() {}

    static int height(View anchor) {
        // A window behind a dialog is not the one the keyboard is typing into.
        if (!anchor.hasWindowFocus()) return 0;
        WindowInsets insets = anchor.getRootWindowInsets();
        if (insets == null) return 0;
        return Math.max(0, Build.VERSION.SDK_INT >= 30 ? Newer.height(insets)
                : insets.getSystemWindowInsetBottom() - insets.getStableInsetBottom());
    }

    /** A new keyboard height always comes with a layout pass. */
    static void watch(View anchor, Runnable changed) {
        int[] last = {-1};
        anchor.getViewTreeObserver().addOnGlobalLayoutListener(() -> {
            int now = height(anchor);
            if (now == last[0]) return;
            last[0] = now;
            changed.run();
        });
    }

    private static final class Newer {
        static int height(WindowInsets insets) {
            return insets.getInsets(WindowInsets.Type.ime()).bottom
                    - insets.getInsetsIgnoringVisibility(WindowInsets.Type.navigationBars()).bottom;
        }
    }
}
