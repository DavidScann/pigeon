package org.messengpui.nativeapp;

import android.graphics.drawable.ColorDrawable;
import android.view.View;
import android.view.Window;
import android.view.WindowManager;

/** Makes a full-screen dialog look like a screen of the app: its colors under the system bars, nothing dimmed. */
final class FullScreen {
    private FullScreen() {}

    static void apply(Window window, Palette palette) {
        window.setBackgroundDrawable(new ColorDrawable(palette.background));
        window.clearFlags(WindowManager.LayoutParams.FLAG_DIM_BEHIND);
        window.addFlags(WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS);
        window.setStatusBarColor(palette.background);
        window.setNavigationBarColor(palette.background);
        if (android.os.Build.VERSION.SDK_INT >= 28) {
            // As the screens under it: the background reaches beside the camera cutout, the insets keep controls clear.
            WindowManager.LayoutParams attributes = window.getAttributes();
            attributes.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            window.setAttributes(attributes);
        }
        View decor = window.getDecorView();
        int light = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
        int now = decor.getSystemUiVisibility();
        decor.setSystemUiVisibility(palette.dark ? now & ~light : now | light);
    }
}
