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

/**
 * A poll in the chat, as short as in Messenger: the question, up to three options with their bars, and a button that
 * opens {@link PollSheet}, where one votes. It comes back with every vote, so it never grows.
 */
final class PollCard extends LinearLayout {
    static final int MAX_WIDTH_DP = 300;

    private final String thread;
    private final Polls.Poll poll;
    private final PollFlow flow;
    private final Palette palette;
    private final PollChoice.Faces faces;
    /** The color of the chat. */
    private final int accent;
    private final Runnable opens;
    private final List<PollChoice> shown = new ArrayList<>();

    PollCard(Context context, Palette palette, String thread, Polls.Poll poll, PollFlow flow, PollChoice.Faces faces,
            int accent, Runnable opens) {
        super(context);
        this.palette = palette;
        this.thread = thread;
        this.poll = poll;
        this.flow = flow;
        this.faces = faces;
        this.accent = accent;
        this.opens = opens;
        setOrientation(VERTICAL);
        setPadding(dp(context, 16), dp(context, 14), dp(context, 16), dp(context, 16));
        setBackground(rounded(context, palette.incoming, 18));
        setOnClickListener(view -> opens.run());
        render();
    }

    static int dp(Context context, int n) { return Math.round(context.getResources().getDisplayMetrics().density * n); }

    static GradientDrawable rounded(Context context, int color, int radius) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(color);
        shape.setCornerRadius(dp(context, radius));
        return shape;
    }

    /** No wider than a bubble, so a wide screen does not stretch it across. */
    @Override protected void onMeasure(int width, int height) {
        int limit = dp(getContext(), MAX_WIDTH_DP);
        if (MeasureSpec.getSize(width) > limit) width = MeasureSpec.makeMeasureSpec(limit, MeasureSpec.getMode(width));
        super.onMeasure(width, height);
    }

    static TextView text(Context context, String value, int size, int color) {
        TextView view = new TextView(context);
        // By the screen's direction, not by the language of the words.
        view.setTextAlignment(TEXT_ALIGNMENT_VIEW_START);
        view.setText(value);
        view.setTextSize(size);
        view.setTextColor(color);
        return view;
    }

    static TextView question(Context context, Palette palette, String value, int size) {
        TextView view = text(context, value, size, palette.ink);
        view.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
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
        addView(question(getContext(), palette, poll.title(), 16), new LayoutParams(-1, -2));
        int people = poll.people();
        if (people > 0) line(Polls.voted(people), 2);
        List<Polls.Choice> some = Polls.leading(poll);
        for (Polls.Choice choice : some) {
            int share = Polls.share(choice.votes, people);
            PollChoice row = new PollChoice(getContext(), palette, choice, share, flow.before(choice.id, share), null,
                    thread, faces, accent);
            shown.add(row);
            addView(row, below(12));
        }
        int rest = poll.choices.size() - some.size();
        if (rest > 0) line(rest == 1 ? "1 more option" : rest + " more options", 12);
        boolean sending = flow.sending(poll.id);
        Button vote = button(getContext(), palette, accent);
        vote.setText(sending ? PollFlow.SENDING : label(poll));
        vote.setEnabled(!sending);
        vote.setAlpha(sending ? 0.6f : 1f);
        vote.setOnClickListener(view -> opens.run());
        addView(vote, below(14));
        String note = sending ? null : flow.note(poll.id);
        if (note != null) line(note, 8);
    }

    private void line(String words, int gap) {
        addView(text(getContext(), words, 13, palette.secondary), below(gap));
    }

    static String label(Polls.Poll poll) { return poll.mine().isEmpty() ? "Vote" : "Change vote"; }

    static Button button(Context context, Palette palette, int accent) {
        Button vote = new Button(context);
        vote.setTextSize(15);
        vote.setAllCaps(false);
        vote.setStateListAnimator(null);
        vote.setGravity(Gravity.CENTER);
        vote.setBackground(rounded(context, accent, 24));
        vote.setTextColor(palette.inkOn(accent));
        // A minimum, not a height: large text makes the button taller instead of cutting its label.
        vote.setMinHeight(dp(context, 48));
        vote.setMinimumHeight(dp(context, 48));
        return vote;
    }

    private LayoutParams below(int gap) {
        LayoutParams place = new LayoutParams(-1, -2);
        place.topMargin = dp(getContext(), gap);
        return place;
    }
}
