package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.util.List;
import java.util.function.Consumer;
import java.util.function.Function;

/** The attachment choices as a sheet from the bottom edge: one row each, with an icon and what limits it. */
final class AttachSheet {
    private AttachSheet() {}

    static LinearLayout content(Context context, Palette palette, float density, String heading,
            List<AttachChoices.Choice> choices, Function<AttachChoices.Kind, Drawable> icon,
            Consumer<AttachChoices.Kind> chosen) {
        LinearLayout sheet = new LinearLayout(context);
        sheet.setOrientation(LinearLayout.VERTICAL);
        sheet.setPadding(0, px(8, density), 0, px(12, density));
        TextView title = text(context, heading, 14, palette.muted);
        title.setPadding(px(16, density), px(8, density), px(16, density), px(8, density));
        sheet.addView(title, new LinearLayout.LayoutParams(-1, -2));
        for (AttachChoices.Choice choice : choices) {
            LinearLayout row = new LinearLayout(context) {
                @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
            };
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setMinimumHeight(px(choice.note.isEmpty() ? 56 : 72, density));
            row.setPadding(px(16, density), px(8, density), px(16, density), px(8, density));
            row.setContentDescription(choice.note.isEmpty() ? choice.label : choice.label + ". " + choice.note);
            row.setFocusable(true);
            row.setOnClickListener(v -> chosen.accept(choice.kind));
            View picture = new View(context);
            picture.setBackground(icon.apply(choice.kind));
            row.addView(picture, new LinearLayout.LayoutParams(px(40, density), px(40, density)));
            LinearLayout words = new LinearLayout(context);
            words.setOrientation(LinearLayout.VERTICAL);
            words.addView(text(context, choice.label, 16, palette.ink));
            if (!choice.note.isEmpty()) words.addView(text(context, choice.note, 14, palette.muted));
            LinearLayout.LayoutParams beside = new LinearLayout.LayoutParams(0, -2, 1);
            beside.setMarginStart(px(16, density));
            row.addView(words, beside);
            sheet.addView(row, new LinearLayout.LayoutParams(-1, -2));
        }
        return sheet;
    }

    /** Puts the content at the bottom edge. It scrolls where the screen is too short for it. */
    static Dialog show(Activity activity, Palette palette, float density, View content) {
        ScrollView scroll = new ScrollView(activity);
        scroll.setClipChildren(false);
        scroll.addView(content);
        return showWhole(activity, palette, density, scroll);
    }

    /** The same for content that scrolls by itself. */
    static Dialog showWhole(Activity activity, Palette palette, float density, View content) {
        Dialog dialog = new Dialog(activity);
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
        dialog.setContentView(content);
        GradientDrawable background = new GradientDrawable();
        // On a black screen a black sheet has no edge.
        background.setColor(palette.dark ? palette.quote : palette.background);
        float corner = 28 * density;
        background.setCornerRadii(new float[]{corner, corner, corner, corner, 0, 0, 0, 0});
        Window window = dialog.getWindow();
        window.setBackgroundDrawable(background);
        window.setGravity(Gravity.BOTTOM);
        rises(window);
        dialog.show();
        window.setLayout(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        return dialog;
    }

    /** Has a sheet come up from the bottom edge and go back below it. */
    static void rises(Window window) {
        Context context = window.getContext();
        // By name: a build of these screens under another package has no such style, and moves as Android does.
        int style = context.getResources().getIdentifier("SheetWindow", "style", context.getPackageName());
        window.setWindowAnimations(style != 0 ? style : android.R.style.Animation_InputMethod);
    }

    private static TextView text(Context context, String value, int size, int color) {
        TextView text = new TextView(context);
        text.setText(value);
        text.setTextSize(size);
        text.setTextColor(color);
        text.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        return text;
    }

    private static int px(int dp, float density) { return Math.round(dp * density); }
}
