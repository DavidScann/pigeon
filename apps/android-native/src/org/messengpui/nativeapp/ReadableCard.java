package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;

/**
 * A shared place or a received poll under a message. Plain text only: no links are made of it, no map is
 * drawn and nothing is fetched. A place leaves the app only when "Open in maps" is tapped. A poll has no
 * vote buttons, since its votes cannot be read here.
 */
final class ReadableCard extends LinearLayout {
    static final int WIDTH_DP = 260;

    private final float density;
    private final GradientDrawable box = new GradientDrawable();
    /** The "Open in maps" button of a place; null on a poll. */
    TextView open;

    ReadableCard(Context context, float density) {
        super(context);
        this.density = density;
        setOrientation(VERTICAL);
        box.setCornerRadius(16 * density);
        setBackground(box);
        setPadding(dp(14), dp(10), dp(14), dp(10));
    }

    private int dp(int n) { return Math.round(density * n); }

    private TextView line(String value, int size, int color) {
        TextView text = new TextView(getContext());
        text.setText(value);
        text.setTextSize(size);
        text.setTextColor(color);
        text.setMaxWidth(dp(WIDTH_DP));
        addView(text, new LayoutParams(-2, -2));
        return text;
    }

    private TextView title(String value, Palette palette, String said) {
        TextView title = line(value, 15, palette.ink);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        // A screen reader hears whose card this is before what is on it.
        title.setContentDescription(said + value);
        return title;
    }

    /** {@code received} is when the message came; {@code tapped} opens the map and may be null. */
    void place(ReadableContent.Place place, String received, Palette palette, int background, String said,
            Runnable tapped) {
        removeAllViews();
        box.setColor(background);
        title(place.title(), palette, said + (place.live ? "Live location. " : "Location. "));
        if (!place.detail().isEmpty()) line(place.detail(), 14, palette.ink);
        if (place.live) line(place.liveLine(received), 13, palette.secondary);
        open = new TextView(getContext()) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        open.setText(ReadableContent.OPEN_MAPS);
        open.setTextSize(15);
        open.setTextColor(palette.linkStrong);
        open.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        open.setGravity(Gravity.CENTER_VERTICAL);
        open.setMinHeight(dp(48));
        open.setFocusable(true);
        open.setOnClickListener(tapped == null ? null : view -> tapped.run());
        open.setVisibility(tapped == null ? View.GONE : View.VISIBLE);
        addView(open, new LayoutParams(-2, -2));
    }

    void poll(ReadableContent.Poll poll, Palette palette, int background, String said) {
        removeAllViews();
        open = null;
        box.setColor(background);
        title(poll.question, palette, said + "Poll. ");
        for (String option : poll.options) {
            TextView row = line("• " + option, 14, palette.ink);
            row.setContentDescription("Option. " + option);
            row.setPadding(0, dp(4), 0, 0);
        }
        TextView note = line(ReadableContent.NO_VOTES, 13, palette.secondary);
        note.setPadding(0, dp(8), 0, 0);
    }
}
