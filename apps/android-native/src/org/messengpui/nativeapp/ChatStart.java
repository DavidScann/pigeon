package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;

/**
 * What stands above the first message of a chat: its picture and name, "View profile" for a person, and the
 * word on encryption. Words from Messenger. One view for each opened chat.
 */
final class ChatStart {
    static final String PROFILE = "View profile";
    static final String ENCRYPTED = "Messages and calls are secured with end-to-end encryption. "
            + "Only people in this chat can read, listen to, or share them.";

    final String thread;
    final LinearLayout view;
    final TextView picture, name, profile, note, missing, restore;

    ChatStart(Context context, float density, Palette palette, String thread) {
        this.thread = thread;
        view = new LinearLayout(context);
        view.setOrientation(LinearLayout.VERTICAL);
        view.setGravity(Gravity.CENTER_HORIZONTAL);
        int side = Math.round(32 * density), edge = Math.round(96 * density);
        view.setPadding(side, Math.round(24 * density), side, Math.round(12 * density));
        picture = new TextView(context);
        picture.setGravity(Gravity.CENTER);
        picture.setTextSize(36);
        picture.setTextColor(Color.WHITE);
        // The name under it says the same.
        picture.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        view.addView(picture, new LinearLayout.LayoutParams(edge, edge));
        name = line(context, 22, palette.ink, Typeface.BOLD);
        view.addView(name, below(12, density));
        profile = line(context, 14, palette.ink, Typeface.BOLD);
        profile.setText(PROFILE);
        profile.setPadding(Math.round(16 * density), 0, Math.round(16 * density), 0);
        profile.setMinHeight(Math.round(48 * density));
        GradientDrawable ground = new GradientDrawable();
        ground.setColor(palette.chip);
        ground.setCornerRadius(24 * density);
        profile.setBackground(ground);
        profile.setVisibility(View.GONE);
        view.addView(profile, below(12, density));
        note = line(context, 14, palette.subtle, Typeface.NORMAL);
        note.setText(ENCRYPTED);
        note.setVisibility(View.GONE);
        view.addView(note, below(12, density));
        missing = line(context, 14, palette.ink, Typeface.NORMAL);
        missing.setText(RestoreHistory.MISSING);
        view.addView(missing, below(24, density));
        restore = line(context, 14, Color.WHITE, Typeface.BOLD);
        restore.setText(RestoreHistory.RESTORE);
        restore.setPadding(Math.round(24 * density), 0, Math.round(24 * density), 0);
        restore.setMinHeight(Math.round(48 * density));
        restore.setFocusable(true);
        GradientDrawable filled = new GradientDrawable();
        filled.setColor(palette.outgoing);
        filled.setCornerRadius(24 * density);
        restore.setBackground(filled);
        view.addView(restore, below(12, density));
        offer(null);
    }

    /** Over a theme's background its words take this ink; 0 for the usual ones. */
    void ink(int color, Palette palette) {
        name.setTextColor(color == 0 ? palette.ink : color);
        note.setTextColor(color == 0 ? palette.subtle : color);
        missing.setTextColor(color == 0 ? palette.ink : color);
    }

    private static TextView line(Context context, int size, int color, int style) {
        TextView made = new TextView(context);
        made.setTextSize(size);
        made.setTextColor(color);
        made.setTypeface(Typeface.create("sans-serif", style));
        made.setGravity(Gravity.CENTER);
        return made;
    }

    private static LinearLayout.LayoutParams below(int dp, float density) {
        LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(-2, -2);
        place.topMargin = Math.round(dp * density);
        return place;
    }

    void title(String title) {
        if (!title.contentEquals(name.getText())) name.setText(title);
        GradientDrawable circle = new GradientDrawable();
        circle.setShape(GradientDrawable.OVAL);
        circle.setColor(NativeInboxAdapter.avatarColor(thread));
        picture.setBackground(circle);
        picture.setText(NativeInboxAdapter.initial(title));
    }

    /** Older messages can be restored by {@code open}; null when they cannot, or are read already. */
    void offer(Runnable open) {
        restore.setOnClickListener(open == null ? null : tapped -> open.run());
        missing.setVisibility(open == null ? View.GONE : View.VISIBLE);
        restore.setVisibility(open == null ? View.GONE : View.VISIBLE);
    }

    /** The chat is with one person, whose page {@code open} shows. */
    void person(Runnable open) {
        profile.setOnClickListener(tapped -> open.run());
        profile.setVisibility(View.VISIBLE);
    }
}
