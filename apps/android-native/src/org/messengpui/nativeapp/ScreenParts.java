package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Color;
import android.graphics.Outline;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.os.Build;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewOutlineProvider;
import android.widget.LinearLayout;
import android.widget.TextView;

/** The parts the full screens of a chat's details and of Settings are drawn from. */
final class ScreenParts {
    private ScreenParts() {}

    /**
     * The box a picture of {@code width}x{@code height} gets: it fits inside {@code maxWidth}x{@code maxHeight},
     * keeps its aspect ratio, and is never thinner than {@code minSide} (the picture is cropped to fill it).
     * A missing size gives {@code fallback}'s ratio.
     */
    static int[] box(int width, int height, int maxWidth, int maxHeight, int minSide, int[] fallback) {
        if (width <= 0 || height <= 0) { width = fallback[0]; height = fallback[1]; }
        double scale = Math.min((double) maxWidth / width, (double) maxHeight / height);
        int w = (int) Math.round(width * scale), h = (int) Math.round(height * scale);
        return new int[]{Math.min(maxWidth, Math.max(minSide, w)), Math.min(maxHeight, Math.max(minSide, h))};
    }

    static int dp(Context context, int n) {
        return Math.round(context.getResources().getDisplayMetrics().density * n);
    }

    static TextView text(Context context, CharSequence value, int size, int color) {
        TextView view = new TextView(context);
        view.setText(value);
        view.setTextSize(size);
        view.setTextColor(color);
        return fromStart(view);
    }

    /**
     * Starts the text at the view's start whatever its own direction, so that a name keeps beside its
     * picture. The view's gravity is ignored from then on; {@link #inCenter} restores it.
     */
    static TextView fromStart(TextView view) {
        view.setTextAlignment(View.TEXT_ALIGNMENT_VIEW_START);
        return view;
    }

    static void inCenter(TextView view) {
        view.setTextAlignment(View.TEXT_ALIGNMENT_GRAVITY);
        view.setGravity(Gravity.CENTER);
    }

    static void heading(View view) {
        if (Build.VERSION.SDK_INT >= 28) view.setAccessibilityHeading(true);
    }

    /** The header's back button. The caller draws its arrow once it is in the header. */
    static TextView backButton(Context context, Runnable back) {
        TextView view = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        view.setContentDescription("Back");
        view.setFocusable(true);
        view.setOnClickListener(v -> back.run());
        return view;
    }

    static void touchable(View view) {
        TypedValue touch = new TypedValue();
        if (view.getContext().getTheme().resolveAttribute(android.R.attr.selectableItemBackground, touch, true))
            view.setBackgroundResource(touch.resourceId);
    }

    /** A search box drawn as the chat list's: a filled capsule, in from the edges by {@code side} dp. */
    static void searchBox(LinearLayout column, android.widget.EditText box, Palette palette, int side) {
        Context context = column.getContext();
        capsule(box, palette);
        LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(-1, -2);
        place.setMarginStart(dp(context, side));
        place.setMarginEnd(dp(context, side));
        place.topMargin = dp(context, 4);
        place.bottomMargin = dp(context, 8);
        column.addView(box, place);
    }

    /** The filled capsule of a search box. */
    static void capsule(android.widget.EditText box, Palette palette) {
        Context context = box.getContext();
        GradientDrawable capsule = new GradientDrawable();
        capsule.setColor(palette.surface);
        capsule.setCornerRadius(dp(context, 24));
        box.setBackground(capsule);
        box.setTextSize(16);
        box.setTextColor(palette.ink);
        box.setHintTextColor(palette.muted);
        box.setMinHeight(dp(context, 48));
        box.setPadding(dp(context, 16), dp(context, 12), dp(context, 16), dp(context, 12));
    }

    /** The bold line over a group of rows. */
    static TextView sectionHeading(Context context, String value, int color) {
        TextView view = text(context, value, 14, color);
        view.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        view.setPadding(dp(context, 16), dp(context, 24), dp(context, 16), dp(context, 8));
        heading(view);
        return view;
    }

    /** A centered line, {@code top} dp under what is before it. */
    static void centered(LinearLayout content, TextView view, int top) {
        Context context = content.getContext();
        inCenter(view);
        view.setPadding(dp(context, 16), dp(context, top), dp(context, 16), 0);
        content.addView(view, new LinearLayout.LayoutParams(-1, -2));
    }

    /** The large round picture over a name. It holds the initial until a picture is painted on it. */
    static TextView picture(LinearLayout content, String initial, int color) {
        Context context = content.getContext();
        TextView picture = round(context, initial, color);
        picture.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        LinearLayout.LayoutParams round = new LinearLayout.LayoutParams(dp(context, 96), dp(context, 96));
        round.gravity = Gravity.CENTER_HORIZONTAL;
        round.topMargin = dp(context, 16);
        content.addView(picture, round);
        return picture;
    }

    /** A circle with an initial, for 96 dp. */
    static TextView round(Context context, String initial, int color) {
        TextView picture = text(context, initial, 38, Color.WHITE);
        inCenter(picture);
        GradientDrawable oval = new GradientDrawable();
        oval.setShape(GradientDrawable.OVAL);
        oval.setColor(color);
        picture.setBackground(oval);
        picture.setOutlineProvider(new ViewOutlineProvider() {
            @Override public void getOutline(View view, Outline outline) {
                outline.setOval(0, 0, view.getWidth(), view.getHeight());
            }
        });
        picture.setClipToOutline(true);
        return picture;
    }
}
