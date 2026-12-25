package org.messengpui.nativeapp;

import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;
import java.util.Set;

/**
 * One poll under its event line. Ticks are local until Vote is pressed; bars, counts and the
 * "your vote" mark always show the server's rows. Every text is plain: no links are made of it.
 */
final class PollCard extends LinearLayout {
    interface Voters {
        void show(Polls.Choice choice);
    }

    /** Opens the one-field form for another option. */
    interface Adder {
        void add(String thread, Polls.Poll poll);
    }

    static final int MAX_WIDTH_DP = 340;

    private final String thread;
    private final Polls.Poll poll;
    private final PollFlow flow;
    private final Palette palette;
    private final Voters voters;
    private final Adder adder;

    PollCard(Context context, Palette palette, String thread, Polls.Poll poll, PollFlow flow, Voters voters,
            Adder adder) {
        super(context);
        this.adder = adder;
        this.thread = thread;
        this.poll = poll;
        this.flow = flow;
        this.palette = palette;
        this.voters = voters;
        setOrientation(VERTICAL);
        setPadding(dp(16), dp(12), dp(16), dp(12));
        setBackground(rounded(palette.incoming));
        render();
    }

    private int dp(int n) { return Math.round(getResources().getDisplayMetrics().density * n); }

    /** No wider than a bubble, so a wide screen does not stretch it across. */
    @Override protected void onMeasure(int width, int height) {
        int limit = dp(MAX_WIDTH_DP);
        if (MeasureSpec.getSize(width) > limit) width = MeasureSpec.makeMeasureSpec(limit, MeasureSpec.getMode(width));
        super.onMeasure(width, height);
    }

    private GradientDrawable rounded(int color) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(color);
        shape.setCornerRadius(dp(18));
        return shape;
    }

    private TextView text(String value, int size, int color) {
        TextView view = new TextView(getContext());
        // By the screen's direction, not by the language of the words.
        view.setTextAlignment(TEXT_ALIGNMENT_VIEW_START);
        view.setText(value);
        view.setTextSize(size);
        view.setTextColor(color);
        return view;
    }

    void render() {
        removeAllViews();
        TextView question = text(poll.title(), 16, palette.ink);
        question.setTypeface(Typeface.DEFAULT_BOLD);
        addView(question, new LayoutParams(-1, -2));
        Set<Long> ticked = flow.selection(poll);
        int most = poll.most();
        for (Polls.Choice choice : poll.choices) {
            CheckBox box = new CheckBox(getContext());
            box.setTextAlignment(TEXT_ALIGNMENT_VIEW_START);
            box.setText(choice.mine ? choice.text + "  ✓ your vote" : choice.text);
            box.setTextSize(14);
            box.setTextColor(palette.ink);
            box.setMinHeight(dp(48));
            box.setButtonTintList(ColorStateList.valueOf(palette.linkStrong));
            box.setChecked(ticked.contains(choice.id));
            box.setEnabled(!flow.sending(poll.id));
            box.setOnClickListener(view -> flow.toggle(poll, choice.id));
            addView(box, new LayoutParams(-1, -2));
            ProgressBar bar = new ProgressBar(getContext(), null, android.R.attr.progressBarStyleHorizontal);
            bar.setMax(1000);
            bar.setProgress(Polls.share(choice.votes, most));
            bar.setProgressTintList(ColorStateList.valueOf(palette.linkStrong));
            addView(bar, new LayoutParams(-1, dp(6)));
            TextView count = text(Polls.count(choice.votes), 12, palette.secondary);
            count.setPadding(0, dp(2), 0, dp(8));
            if (!choice.voters.isEmpty()) {
                count.setText(Polls.count(choice.votes) + " · who voted");
                count.setMinHeight(dp(48));
                count.setGravity(Gravity.CENTER_VERTICAL);
                count.setContentDescription("Show who voted for " + choice.text + ", " + Polls.count(choice.votes));
                count.setOnClickListener(view -> voters.show(choice));
            }
            addView(count, new LayoutParams(-1, -2));
        }
        if (poll.choices.size() < Polls.MAX_OPTIONS) {
            TextView more = new TextView(getContext()) {
                @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
            };
            more.setText("Add option");
            more.setTextSize(14);
            more.setTextColor(palette.link);
            more.setGravity(Gravity.CENTER);
            more.setMinHeight(dp(48));
            more.setFocusable(true);
            more.setEnabled(!flow.sending(poll.id));
            more.setOnClickListener(view -> adder.add(thread, poll));
            addView(more, new LayoutParams(-1, -2));
        }
        Button vote = new Button(getContext());
        vote.setText("Vote");
        vote.setAllCaps(false);
        boolean ready = flow.canVote(poll);
        vote.setEnabled(ready);
        vote.setStateListAnimator(null);
        vote.setBackground(rounded(ready ? palette.linkStrong : palette.divider));
        vote.setTextColor(ready ? palette.inkOn(palette.linkStrong) : palette.muted);
        vote.setOnClickListener(view -> flow.vote(thread, poll));
        // A minimum, not a height: large text makes the button taller instead of cutting its label.
        vote.setMinHeight(dp(48));
        vote.setMinimumHeight(dp(48));
        addView(vote, new LayoutParams(-1, -2));
        String note = flow.sending(poll.id) ? PollFlow.SENDING : flow.note(poll.id);
        if (note != null) addView(text(note, 12, palette.secondary), new LayoutParams(-1, -2));
    }
}
