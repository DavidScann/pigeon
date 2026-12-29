package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;
import java.util.Set;

/**
 * One poll under an event line. Marks are local until Vote is pressed, and the button is only there when they
 * differ from the vote that counts. Bars, pictures and numbers always show the server's rows. Every text is
 * plain: no links are made of it.
 */
final class PollCard extends LinearLayout {
    interface Voters {
        void show(Polls.Choice choice);
    }

    /** Opens the one-field form for another option. */
    interface Adder {
        void add(String thread, Polls.Poll poll);
    }

    static final int MAX_WIDTH_DP = 300;

    private final String thread;
    private final Polls.Poll poll;
    private final PollFlow flow;
    private final Palette palette;
    private final Voters voters;
    private final Adder adder;
    private final PollChoice.Faces faces;
    private final List<PollChoice> shown = new ArrayList<>();

    PollCard(Context context, Palette palette, String thread, Polls.Poll poll, PollFlow flow, Voters voters,
            Adder adder, PollChoice.Faces faces) {
        super(context);
        this.faces = faces;
        this.adder = adder;
        this.thread = thread;
        this.poll = poll;
        this.flow = flow;
        this.palette = palette;
        this.voters = voters;
        setOrientation(VERTICAL);
        setPadding(dp(12), dp(14), dp(12), dp(12));
        setBackground(rounded(palette.incoming, 18));
        render();
    }

    private int dp(int n) { return Math.round(getResources().getDisplayMetrics().density * n); }

    /** No wider than a bubble, so a wide screen does not stretch it across. */
    @Override protected void onMeasure(int width, int height) {
        int limit = dp(MAX_WIDTH_DP);
        if (MeasureSpec.getSize(width) > limit) width = MeasureSpec.makeMeasureSpec(limit, MeasureSpec.getMode(width));
        super.onMeasure(width, height);
    }

    private GradientDrawable rounded(int color, int radius) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(color);
        shape.setCornerRadius(dp(radius));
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

    /** Lets go of the pictures of a card that is taken away. */
    void release() {
        for (PollChoice row : shown) row.release();
        shown.clear();
    }

    void render() {
        release();
        removeAllViews();
        TextView question = text(poll.title(), 16, palette.ink);
        question.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        question.setPaddingRelative(dp(4), 0, dp(4), 0);
        addView(question, new LayoutParams(-1, -2));
        TextView total = text(poll.votes() == 0 ? "No votes yet" : Polls.count(poll.votes()), 13, palette.secondary);
        total.setPaddingRelative(dp(4), dp(2), dp(4), dp(4));
        addView(total, new LayoutParams(-1, -2));
        Set<Long> ticked = flow.selection(poll);
        boolean sending = flow.sending(poll.id);
        int most = poll.most();
        boolean folds = Polls.folds(poll), whole = !folds || flow.unfolded(poll.id);
        for (Polls.Choice choice : whole ? poll.choices : Polls.leading(poll, ticked)) {
            boolean picked = ticked.contains(choice.id);
            PollChoice row = new PollChoice(getContext(), palette, choice, most, picked, thread, faces);
            row.setSelected(picked);
            row.who.setSelected(false);
            row.setFocusable(true);
            row.setOnClickListener(view -> flow.toggle(poll, choice.id));
            row.setEnabled(!sending);
            row.asks(choice, () -> voters.show(choice));
            shown.add(row);
            addView(row, below(6));
        }
        if (folds) {
            button(whole ? "Show fewer" : "Show all " + poll.choices.size() + " options", () -> flow.fold(poll.id));
        }
        if (poll.choices.size() < Polls.MAX_OPTIONS) {
            button("Add option", () -> adder.add(thread, poll)).setEnabled(!sending);
        }
        if (flow.canVote(poll)) {
            Button vote = new Button(getContext());
            vote.setText("Vote");
            vote.setTextSize(15);
            vote.setAllCaps(false);
            vote.setStateListAnimator(null);
            vote.setBackground(rounded(palette.linkStrong, 12));
            vote.setTextColor(palette.inkOn(palette.linkStrong));
            vote.setOnClickListener(view -> flow.vote(thread, poll));
            // A minimum, not a height: large text makes the button taller instead of cutting its label.
            vote.setMinHeight(dp(48));
            vote.setMinimumHeight(dp(48));
            addView(vote, below(0));
        }
        String note = sending ? PollFlow.SENDING : flow.note(poll.id);
        if (note != null) {
            TextView said = text(note, 13, palette.secondary);
            said.setPaddingRelative(dp(4), dp(8), dp(4), 0);
            addView(said, new LayoutParams(-1, -2));
        }
    }

    private TextView button(String label, Runnable pressed) {
        TextView button = new TextView(getContext()) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        button.setText(label);
        button.setTextSize(15);
        button.setTextColor(palette.link);
        button.setGravity(Gravity.CENTER);
        button.setMinHeight(dp(48));
        button.setFocusable(true);
        button.setOnClickListener(view -> pressed.run());
        addView(button, new LayoutParams(-1, -2));
        return button;
    }

    private LayoutParams below(int gap) {
        LayoutParams place = new LayoutParams(-1, -2);
        place.topMargin = dp(gap);
        return place;
    }
}
