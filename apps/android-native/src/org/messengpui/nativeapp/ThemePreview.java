package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.view.View;
import android.view.Window;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.util.function.BooleanSupplier;

/** A chat's theme at full size, with two made-up messages in it, to take or to leave. */
final class ThemePreview {
    private final Activity activity;
    private final Dialog dialog;

    /**
     * @param photo the photo behind the messages, or null for the look's own background
     * @param select what taking it does; false leaves the preview open
     */
    ThemePreview(Activity activity, Palette palette, ThemeScreen themes, ThemeLook look, byte[] photo, String name,
            String whom, BooleanSupplier select) {
        this.activity = activity;
        dialog = FullScreen.dialog(activity, palette);
        LinearLayout page = new LinearLayout(activity);
        page.setOrientation(LinearLayout.VERTICAL);
        page.setFitsSystemWindows(true);

        LinearLayout head = new LinearLayout(activity);
        head.setOrientation(LinearLayout.VERTICAL);
        head.setBackgroundColor(look.bar);
        head.setPadding(dp(16), dp(12), dp(16), dp(12));
        TextView title = ScreenParts.text(activity, "Previewing " + name, 18, look.barInk);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        ScreenParts.inCenter(title);
        ScreenParts.heading(title);
        head.addView(title, new LinearLayout.LayoutParams(-1, -2));
        TextView under = ScreenParts.text(activity, whom, 14, look.barLine);
        ScreenParts.inCenter(under);
        head.addView(under, new LinearLayout.LayoutParams(-1, -2));
        page.addView(head, new LinearLayout.LayoutParams(-1, -2));

        FrameLayout chat = new FrameLayout(activity);
        ImageView behind = new ImageView(activity);
        behind.setScaleType(ImageView.ScaleType.CENTER_CROP);
        behind.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        behind.setBackground(look.background.length == 0 ? shape(new int[] {palette.background}, 0) : shape(look.background, 0));
        chat.addView(behind, new FrameLayout.LayoutParams(-1, -1));
        LinearLayout messages = new LinearLayout(activity);
        messages.setOrientation(LinearLayout.VERTICAL);
        messages.setGravity(Gravity.BOTTOM);
        messages.setPadding(dp(16), dp(16), dp(12), dp(16));
        message(messages, palette, look, false, "This is how messages from others look.");
        message(messages, palette, look, true, "And this is how yours look.");
        ScrollView scroll = new ScrollView(activity);
        scroll.setFillViewport(true);
        scroll.addView(messages, new ScrollView.LayoutParams(-1, -2));
        chat.addView(scroll, new FrameLayout.LayoutParams(-1, -1));
        page.addView(chat, new LinearLayout.LayoutParams(-1, 0, 1));

        LinearLayout foot = new LinearLayout(activity);
        foot.setBackgroundColor(look.box);
        foot.setPadding(dp(12), dp(12), dp(12), dp(12));
        foot.addView(button("Cancel", look.fieldInk, look.field, this::dismiss), half(0));
        foot.addView(button("Select", NativeLook.inkNative(look.boxKeys), look.boxKeys, () -> {
            if (select.getAsBoolean()) dismiss();
        }), half(8));
        page.addView(foot, new LinearLayout.LayoutParams(-1, -2));

        dialog.setContentView(page);
        Window window = dialog.getWindow();
        FullScreen.apply(window, palette);
        window.setStatusBarColor(look.bar);
        window.setNavigationBarColor(look.box);
        FullScreen.statusIcons(window, NativeLook.inkNative(look.bar) == Color.WHITE);
        FullScreen.footIcons(window, NativeLook.inkNative(look.box) == Color.WHITE);
        if (look.picture.isEmpty()) return;
        View screen = activity.getWindow().getDecorView();
        themes.picture(look, photo, Math.max(1, screen.getWidth()), Math.max(1, screen.getHeight()), made -> {
            if (made != null) behind.setImageBitmap(made);
        });
    }

    void show() { FullScreen.show(dialog); }

    boolean showing() { return dialog.isShowing(); }

    void dismiss() { dialog.dismiss(); }

    private int dp(int n) { return ScreenParts.dp(activity, n); }

    private void message(LinearLayout into, Palette palette, ThemeLook look, boolean own, String words) {
        ThemeLook.Fill fill = own ? look.own : look.other;
        TextView body = ScreenParts.text(activity, words, 16, fill == null ? palette.ink : fill.ink);
        body.setBackground(shape(fill == null ? new int[] {palette.incoming} : fill.colors, 18));
        body.setPadding(dp(12), dp(8), dp(12), dp(8));
        body.setMaxWidth(dp(280));
        LinearLayout.LayoutParams at = new LinearLayout.LayoutParams(-2, -2);
        at.gravity = own ? Gravity.END : Gravity.START;
        at.topMargin = dp(8);
        into.addView(body, at);
    }

    private GradientDrawable shape(int[] stops, int corner) {
        GradientDrawable shape = stops.length < 2 ? new GradientDrawable()
                : new GradientDrawable(GradientDrawable.Orientation.TOP_BOTTOM, stops);
        if (stops.length < 2) shape.setColor(stops[0]);
        shape.setCornerRadius(dp(corner));
        return shape;
    }

    private TextView button(String words, int ink, int ground, Runnable press) {
        TextView button = new TextView(activity) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        button.setText(words);
        button.setTextSize(16);
        button.setTextColor(ink);
        button.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        button.setGravity(Gravity.CENTER);
        button.setMinHeight(dp(48));
        button.setPadding(dp(16), dp(8), dp(16), dp(8));
        button.setBackground(shape(new int[] {ground}, 24));
        button.setFocusable(true);
        button.setOnClickListener(view -> press.run());
        return button;
    }

    private LinearLayout.LayoutParams half(int before) {
        LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(0, -2, 1);
        place.setMarginStart(dp(before));
        return place;
    }
}
