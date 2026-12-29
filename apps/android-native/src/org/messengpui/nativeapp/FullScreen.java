package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.graphics.Insets;
import android.graphics.drawable.ColorDrawable;
import android.view.Gravity;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

/** Makes a full-screen dialog look like a screen of the app: its colors under the system bars, nothing dimmed. */
final class FullScreen {
    private FullScreen() {}

    /** A screen of its own over the activity, in the palette's colors. */
    static Dialog dialog(Activity activity, Palette palette) {
        Dialog dialog = new Dialog(activity, palette.dark ? android.R.style.Theme_Material_NoActionBar
                : android.R.style.Theme_Material_Light_NoActionBar);
        slides(dialog.getWindow());
        return dialog;
    }

    /** Has a page come in from the end side and leave to it, as in Messenger. */
    static void slides(Window window) {
        if (window == null) return;
        Context context = window.getContext();
        // By name: a build of these screens under another package has no such style, and moves as Android does.
        int style = context.getResources().getIdentifier("PageWindow", "style", context.getPackageName());
        if (style != 0) window.setWindowAnimations(style);
    }

    /**
     * Fills the dialog with a header over a scrolling column, which is returned. The header holds the
     * back button and, when given, a title.
     */
    static LinearLayout column(Context context, Dialog dialog, Palette palette, TextView back, TextView title) {
        LinearLayout content = new LinearLayout(context);
        content.setOrientation(LinearLayout.VERTICAL);
        content.setPadding(0, 0, 0, ScreenParts.dp(context, 24));
        ScrollView scroll = new ScrollView(context);
        scroll.addView(content, new ScrollView.LayoutParams(-1, -2));
        frame(context, dialog, palette, back, title).addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        return content;
    }

    /** As {@link #column}, with only the header in it: the caller adds what is under it, a list for example. */
    static LinearLayout frame(Context context, Dialog dialog, Palette palette, TextView back, TextView title) {
        LinearLayout column = new LinearLayout(context);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setFitsSystemWindows(true);

        LinearLayout header = new LinearLayout(context);
        header.setGravity(Gravity.CENTER_VERTICAL);
        header.setPadding(ScreenParts.dp(context, 4), ScreenParts.dp(context, 8), ScreenParts.dp(context, 4), ScreenParts.dp(context, 8));
        header.addView(back, new LinearLayout.LayoutParams(ScreenParts.dp(context, 48), ScreenParts.dp(context, 48)));
        if (title != null) {
            LinearLayout.LayoutParams beside = new LinearLayout.LayoutParams(0, -2, 1);
            beside.setMarginStart(ScreenParts.dp(context, 4));
            header.addView(title, beside);
        }
        column.addView(header);
        dialog.setContentView(column);
        Window window = dialog.getWindow();
        if (window != null) { apply(window, palette); CallBar.over(window); }
        return column;
    }

    /** Shows a dialog made by {@link #dialog} over the whole window. */
    static void show(Dialog dialog) {
        Window window = dialog.getWindow();
        dialog.show();
        if (window != null) window.setLayout(-1, -1);
    }

    static void apply(Window window, Palette palette) {
        LockGate.guard(window);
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

    /**
     * Has the window paint the screen's color and {@code root} not, so that no pixel is painted twice in every
     * frame. {@link WebChatTools#dim} is the one time the root paints it.
     */
    static void paint(android.app.Activity activity, View root, Palette palette) {
        activity.getWindow().setBackgroundDrawable(new ColorDrawable(palette.background));
        root.setBackground(null);
    }

    /** Light icons in the status bar, for a dark color behind them, or dark ones. */
    static void statusIcons(Window window, boolean light) {
        View decor = window.getDecorView();
        int now = decor.getSystemUiVisibility();
        decor.setSystemUiVisibility(light ? now & ~View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR
                : now | View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR);
    }

    /** As {@link #statusIcons}, in the navigation bar. */
    static void footIcons(Window window, boolean light) {
        View decor = window.getDecorView();
        int now = decor.getSystemUiVisibility();
        decor.setSystemUiVisibility(light ? now & ~View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR
                : now | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR);
    }

    /**
     * Lets a sheet at the bottom edge fill the space behind the navigation bar, with its rows kept clear of it and of the
     * keyboard.
     */
    static void underNavigation(Window window, Palette palette) {
        if (android.os.Build.VERSION.SDK_INT < 30) return;
        WindowManager.LayoutParams attributes = window.getAttributes();
        attributes.setFitInsetsTypes(WindowInsets.Type.statusBars());
        window.setAttributes(attributes);
        View decor = window.getDecorView();
        decor.setOnApplyWindowInsetsListener((view, insets) -> {
            Insets bars = insets.getInsets(WindowInsets.Type.navigationBars() | WindowInsets.Type.displayCutout()
                    | WindowInsets.Type.ime());
            view.setPadding(bars.left, 0, bars.right, bars.bottom);
            return WindowInsets.CONSUMED;
        });
        window.getInsetsController().setSystemBarsAppearance(
                palette.dark ? 0 : WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS,
                WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS);
        decor.requestApplyInsets();
    }
}
