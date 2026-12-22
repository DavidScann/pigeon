package org.messengpui.nativeapp;

import android.graphics.Insets;
import android.graphics.drawable.ColorDrawable;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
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

    /** Light icons in the status bar, for a dark color behind them, or dark ones. */
    static void statusIcons(Window window, boolean light) {
        View decor = window.getDecorView();
        int now = decor.getSystemUiVisibility();
        decor.setSystemUiVisibility(light ? now & ~View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR
                : now | View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR);
    }

    /** Lets a sheet at the bottom edge fill the space behind the navigation bar, with its rows kept clear of it. */
    static void underNavigation(Window window, Palette palette) {
        if (android.os.Build.VERSION.SDK_INT < 30) return;
        WindowManager.LayoutParams attributes = window.getAttributes();
        attributes.setFitInsetsTypes(WindowInsets.Type.statusBars());
        window.setAttributes(attributes);
        View decor = window.getDecorView();
        decor.setOnApplyWindowInsetsListener((view, insets) -> {
            Insets bars = insets.getInsets(WindowInsets.Type.navigationBars() | WindowInsets.Type.displayCutout());
            view.setPadding(bars.left, 0, bars.right, bars.bottom);
            return WindowInsets.CONSUMED;
        });
        window.getInsetsController().setSystemBarsAppearance(
                palette.dark ? 0 : WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS,
                WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS);
        decor.requestApplyInsets();
    }
}
