package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.view.View;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.Executor;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.BiConsumer;
import java.util.function.BooleanSupplier;

/**
 * Who reacted to one message, for a sheet from the bottom edge: a row of filters and one row per person, a
 * page at a time, from what this device has saved. It asks the server for nothing.
 *
 * <p>Implementation choice: the arrangement is not taken from a capture of Messenger.
 */
final class ReactionSheet {
    /** The saved reactions. Both are called off the main thread and answer null when unreadable. */
    interface Source {
        /** As {@code NativeInbox.reactionCountsNative}. */
        String[] counts();
        /** As {@code NativeInbox.reactionPeopleNative}. */
        NativeInbox.Reaction[] people(String after, String emoji);
    }

    static final String LOADING = "Loading reactions…", FAILED = "Couldn’t load reactions",
            NONE = "No reactions to show", TAKE_BACK = "Tap to remove";

    private final Context context;
    private final Palette palette;
    private final String owner;
    private final Source source;
    private final Executor worker, main;
    private final BiConsumer<TextView, String> picture;
    private final BooleanSupplier takeBack;
    private final Runnable close, refused;
    private final LinearLayout view, filters, people, pager;
    /** The sender each page up to this one begins after; the first begins at the start. */
    private final List<String> starts = new ArrayList<>();
    /** The emoji the list is filtered by, or null for all. */
    private String chosen;
    /** The counts the filters were built from. */
    private String[] counted;
    private int generation;

    /**
     * @param takeBack removes the viewer's own reaction and says whether that was taken; null where it cannot
     *                 be removed, which leaves their row as any other
     */
    ReactionSheet(Context context, Palette palette, String owner, Source source, Executor worker, Executor main,
            BiConsumer<TextView, String> picture, BooleanSupplier takeBack, Runnable close, Runnable refused) {
        this.context = context;
        this.palette = palette;
        this.owner = owner;
        this.source = source;
        this.worker = worker;
        this.main = main;
        this.picture = picture;
        this.takeBack = takeBack;
        this.close = close;
        this.refused = refused;
        view = column();
        view.setPadding(0, dp(8), 0, dp(8));
        TextView title = ScreenParts.text(context, "Reactions", 16, palette.ink);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        title.setPadding(dp(16), dp(8), dp(16), dp(8));
        ScreenParts.heading(title);
        view.addView(title, new LinearLayout.LayoutParams(-1, -2));
        HorizontalScrollView across = new HorizontalScrollView(context);
        across.setHorizontalScrollBarEnabled(false);
        filters = new LinearLayout(context);
        filters.setPadding(dp(16), 0, dp(16), 0);
        across.addView(filters);
        view.addView(across, new LinearLayout.LayoutParams(-1, -2));
        people = column();
        view.addView(people, new LinearLayout.LayoutParams(-1, -2));
        pager = new LinearLayout(context);
        pager.setGravity(Gravity.END);
        pager.setPadding(dp(12), 0, dp(12), 0);
        view.addView(pager, new LinearLayout.LayoutParams(-1, -2));
        note(LOADING);
    }

    View view() { return view; }

    void open() {
        starts.clear();
        starts.add(null);
        load();
    }

    private void load() {
        int asked = ++generation;
        String after = starts.get(starts.size() - 1), emoji = chosen;
        try {
            worker.execute(() -> {
                String[] counts = source.counts();
                NativeInbox.Reaction[] found = source.people(after, emoji);
                main.execute(() -> {
                    if (asked == generation) show(counts, found);
                });
            });
        } catch (RejectedExecutionException busy) {
            show(null, null);
        }
    }

    private void show(String[] counts, NativeInbox.Reaction[] found) {
        pager.removeAllViews();
        if (counts == null || counts.length == 0 || found == null) {
            note(FAILED);
            return;
        }
        if (!Arrays.equals(counts, counted)) filters(counts);
        mark();
        people.removeAllViews();
        int count = Math.min(found.length, NativeInbox.REACTION_PAGE);
        if (count == 0) note(NONE);
        for (int i = 0; i < count; i++) person(found[i]);
        if (starts.size() > 1) page("Previous", () -> starts.remove(starts.size() - 1));
        if (found.length > count) page("Next", () -> starts.add(found[count - 1].sender));
    }

    private void filters(String[] counts) {
        counted = counts;
        filters.removeAllViews();
        filter(null, "All " + counts[0]);
        for (int i = 1; i + 1 < counts.length; i += 2) filter(counts[i], counts[i] + " " + counts[i + 1]);
    }

    private void filter(String emoji, String label) {
        TextView chip = button(label, 15, palette.ink);
        chip.setTag(emoji);
        chip.setPadding(dp(16), 0, dp(16), 0);
        chip.setOnClickListener(v -> {
            if (emoji == null ? chosen == null : emoji.equals(chosen)) return;
            chosen = emoji;
            mark();
            open();
        });
        LinearLayout.LayoutParams beside = new LinearLayout.LayoutParams(-2, -2);
        beside.setMarginStart(dp(8));
        filters.addView(chip, beside);
    }

    /** Shows which filter is on, without rebuilding the row under a screen reader's finger. */
    private void mark() {
        for (int i = 0; i < filters.getChildCount(); i++) {
            TextView chip = (TextView) filters.getChildAt(i);
            Object emoji = chip.getTag();
            boolean on = emoji == null ? chosen == null : emoji.equals(chosen);
            GradientDrawable pill = new GradientDrawable();
            pill.setCornerRadius(dp(24));
            pill.setColor(on ? palette.chip : palette.background);
            pill.setStroke(dp(1), on ? palette.linkStrong : palette.divider);
            chip.setBackground(pill);
            String said = chip.getText().toString();
            chip.setContentDescription(said + (on ? ", selected" : ""));
        }
    }

    private void person(NativeInbox.Reaction reaction) {
        boolean removes = takeBack != null && reaction.sender.equals(owner);
        LinearLayout row = new LinearLayout(context) {
            @Override public CharSequence getAccessibilityClassName() {
                return removes ? "android.widget.Button" : super.getAccessibilityClassName();
            }
        };
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setMinimumHeight(dp(56));
        row.setPadding(dp(16), dp(8), dp(16), dp(8));
        row.setFocusable(true);
        TextView circle = new TextView(context);
        circle.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        InitialDrawable.fill(circle, reaction.sender, initialOf(reaction));
        picture.accept(circle, reaction.sender);
        row.addView(circle, new LinearLayout.LayoutParams(dp(40), dp(40)));
        LinearLayout words = column();
        String who = reaction.who(owner);
        words.addView(line(who, 16, palette.ink));
        if (removes) words.addView(line(TAKE_BACK, 14, palette.muted));
        LinearLayout.LayoutParams between = new LinearLayout.LayoutParams(0, -2, 1);
        between.setMarginStart(dp(16));
        between.setMarginEnd(dp(16));
        row.addView(words, between);
        row.addView(line(reaction.emoji, 22, palette.ink), new LinearLayout.LayoutParams(-2, -2));
        row.setContentDescription(who + ", " + reaction.emoji + (removes ? ". " + TAKE_BACK : ""));
        if (removes) {
            ScreenParts.touchable(row);
            row.setOnClickListener(v -> {
                if (!takeBack.getAsBoolean()) refused.run();
                close.run();
            });
        }
        people.addView(row, new LinearLayout.LayoutParams(-1, -2));
    }

    /** The name a circle takes its letter from. One's own never comes from the placeholder for a name. */
    private String initialOf(NativeInbox.Reaction reaction) {
        if (!reaction.sender.equals(owner)) return NativeInbox.Message.personName(reaction.name, reaction.sender);
        String saved = SettingsRows.accountName(reaction.name, owner);
        return saved.isEmpty() || saved.equals(NativeInbox.Message.NAMELESS) ? "You" : saved;
    }

    private void page(String label, Runnable move) {
        TextView to = button(label, 15, palette.linkStrong);
        to.setPadding(dp(12), 0, dp(12), 0);
        int shown = generation;
        to.setOnClickListener(v -> {
            // A second press before the page arrives must not move twice.
            if (shown != generation) return;
            move.run();
            load();
            // A new page starts at its top, not where the button was.
            if (view.getParent() instanceof ScrollView) ((ScrollView) view.getParent()).scrollTo(0, 0);
        });
        ScreenParts.touchable(to);
        pager.addView(to, new LinearLayout.LayoutParams(-2, -2));
    }

    /** One line in place of the people. */
    private void note(String value) {
        people.removeAllViews();
        TextView text = ScreenParts.text(context, value, 14, palette.muted);
        ScreenParts.centered(people, text, 24);
    }

    private TextView button(String label, int size, int color) {
        TextView button = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        button.setText(label);
        button.setTextSize(size);
        button.setTextColor(color);
        button.setGravity(Gravity.CENTER);
        button.setMinWidth(dp(48));
        button.setMinimumHeight(dp(48));
        button.setFocusable(true);
        return button;
    }

    /** Words the row's own description already says. */
    private TextView line(String value, int size, int color) {
        TextView text = ScreenParts.text(context, value, size, color);
        text.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        return text;
    }

    private LinearLayout column() {
        LinearLayout column = new LinearLayout(context);
        column.setOrientation(LinearLayout.VERTICAL);
        return column;
    }

    private int dp(int n) { return ScreenParts.dp(context, n); }
}
