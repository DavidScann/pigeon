package org.messengpui.nativeapp;

import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;

/**
 * A shared place, a contact card, a file or a received poll under a message. Plain text only: no links are made of it, no map is
 * drawn and nothing is fetched. A place or a contact leaves the app only when a button is tapped. A received poll
 * has no vote buttons. It shows counts only where its votes can be opened.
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
        setPadding(dp(16), dp(12), dp(16), dp(12));
    }

    private int dp(int n) { return Math.round(density * n); }

    private TextView line(String value, int size, int color) { return line(this, value, size, color); }

    private TextView line(LinearLayout into, String value, int size, int color) {
        TextView text = new TextView(getContext());
        text.setText(value);
        text.setTextSize(size);
        text.setTextColor(color);
        text.setMaxWidth(dp(WIDTH_DP));
        into.addView(text, new LayoutParams(-2, -2));
        return text;
    }

    private TextView title(String value, Palette palette, String said) {
        TextView title = line(value, 14, palette.ink);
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
        if (place.live) line(place.liveLine(received), 14, palette.secondary);
        open = button(ReadableContent.OPEN_MAPS, palette, tapped);
        // The button brings its own room below its word.
        setPadding(dp(16), dp(12), dp(16), tapped == null ? dp(12) : 0);
    }

    private TextView button(String value, Palette palette, Runnable tapped) {
        TextView button = new TextView(getContext()) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        button.setText(value);
        button.setTextSize(14);
        button.setTextColor(palette.linkStrong);
        button.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        button.setGravity(Gravity.CENTER_VERTICAL);
        button.setMaxWidth(dp(WIDTH_DP));
        button.setMinHeight(dp(48));
        button.setFocusable(true);
        button.setOnClickListener(tapped == null ? null : view -> tapped.run());
        button.setVisibility(tapped == null ? View.GONE : View.VISIBLE);
        addView(button, new LayoutParams(-2, -2));
        return button;
    }

    /** {@code size} is 0 while it is not known; {@code then} is what TalkBack hears after the name and size. */
    void file(String name, long size, Palette palette, int background, String said, String then) {
        removeAllViews();
        open = null;
        box.setColor(background);
        String called = name == null || name.trim().isEmpty() ? "File" : name.trim();
        String large = size <= 0 ? "" : android.text.format.Formatter.formatShortFileSize(getContext(), size);
        LinearLayout row = new LinearLayout(getContext());
        row.setGravity(Gravity.CENTER_VERTICAL);
        View mark = new View(getContext());
        mark.setBackground(new FileMark(palette.secondary, background));
        LayoutParams left = new LayoutParams(dp(40), dp(40));
        left.setMarginEnd(dp(12));
        row.addView(mark, left);
        LinearLayout words = new LinearLayout(getContext());
        words.setOrientation(VERTICAL);
        row.addView(words, new LayoutParams(-2, -2));
        addView(row, new LayoutParams(-2, -2));
        TextView title = line(words, called, 14, palette.ink);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        title.setMaxWidth(dp(WIDTH_DP - 80));
        title.setMaxLines(2);
        // The end of a name says what the file is.
        title.setEllipsize(android.text.TextUtils.TruncateAt.MIDDLE);
        title.setContentDescription(said + "File. " + called + (large.isEmpty() ? then : ""));
        if (!large.isEmpty()) line(words, large, 14, palette.secondary).setContentDescription(large + then);
    }

    /** A sheet with a folded corner on a disc. */
    private static final class FileMark extends android.graphics.drawable.Drawable {
        private final android.graphics.Paint paint = new android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG);
        private final android.graphics.Path sheet = new android.graphics.Path();
        private final int disc, page;

        FileMark(int disc, int page) { this.disc = disc; this.page = page; }

        @Override public void draw(android.graphics.Canvas canvas) {
            android.graphics.Rect b = getBounds();
            float r = Math.min(b.width(), b.height()) / 2f, x = b.exactCenterX(), y = b.exactCenterY();
            float w = r * .36f, h = r * .48f, fold = r * .3f;
            paint.setColor(disc);
            canvas.drawCircle(x, y, r, paint);
            paint.setColor(page);
            sheet.reset();
            sheet.moveTo(x - w, y - h);
            sheet.lineTo(x + w - fold, y - h);
            sheet.lineTo(x + w, y - h + fold);
            sheet.lineTo(x + w, y + h);
            sheet.lineTo(x - w, y + h);
            sheet.close();
            canvas.drawPath(sheet, paint);
        }

        @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); }
        @Override public void setColorFilter(android.graphics.ColorFilter filter) { paint.setColorFilter(filter); }
        @Override @SuppressWarnings("deprecation") public int getOpacity() {
            return android.graphics.PixelFormat.TRANSLUCENT;
        }
    }

    /** {@code tapped} takes the number of the detail, or -1 for "Add to contacts"; it may be null. */
    void contact(ReadableContent.Contact contact, Palette palette, int background, String said,
            java.util.function.IntConsumer tapped) {
        removeAllViews();
        open = null;
        box.setColor(background);
        title(contact.title(), palette, said + "Contact. ");
        for (int i = 0; i < contact.details.size(); i++) {
            int at = i;
            button(contact.details.get(i).label(), palette, tapped == null ? null : () -> tapped.accept(at));
        }
        button(ReadableContent.ADD_CONTACT, palette, tapped == null ? null : () -> tapped.accept(-1));
    }

    /**
     * {@code votes} holds the counted votes of a poll whose key is kept, and is null for any other.
     * {@code voters} is asked who chose an option, and may be null.
     */
    void poll(ReadableContent.Poll poll, Polls.Poll votes, Palette palette, int background, String said,
            java.util.function.Consumer<Polls.Choice> voters) {
        removeAllViews();
        open = null;
        box.setColor(background);
        title(poll.question, palette, said + "Poll. ");
        if (votes == null) {
            for (String option : poll.options) option("• " + option, "Option. " + option, palette);
        } else {
            int most = votes.most();
            for (Polls.Choice choice : votes.choices) {
                option(choice.mine ? choice.text + "  ✓ your vote" : choice.text,
                        "Option. " + choice.text + (choice.mine ? ", your vote" : ""), palette);
                ProgressBar bar = new ProgressBar(getContext(), null, android.R.attr.progressBarStyleHorizontal);
                bar.setMax(1000);
                bar.setProgress(Polls.share(choice.votes, most));
                bar.setProgressTintList(ColorStateList.valueOf(palette.linkStrong));
                addView(bar, new LayoutParams(dp(WIDTH_DP - 28), dp(6)));
                TextView count = line(Polls.count(choice.votes), 12, palette.secondary);
                if (voters != null && !choice.voters.isEmpty()) {
                    count.setText(Polls.count(choice.votes) + " · who voted");
                    count.setMinHeight(dp(48));
                    count.setGravity(Gravity.CENTER_VERTICAL);
                    count.setFocusable(true);
                    count.setContentDescription("Show who voted for " + choice.text + ", " + Polls.count(choice.votes));
                    count.setOnClickListener(view -> voters.accept(choice));
                }
            }
        }
        TextView note = line(votes == null ? ReadableContent.NO_VOTES : ReadableContent.NO_VOTING, 13,
                palette.secondary);
        note.setPadding(0, dp(8), 0, 0);
    }

    private void option(String shown, String said, Palette palette) {
        TextView row = line(shown, 14, palette.ink);
        row.setContentDescription(said);
        row.setPadding(0, dp(4), 0, 0);
    }
}
