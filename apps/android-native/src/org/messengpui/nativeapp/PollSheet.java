package org.messengpui.nativeapp;

import android.content.Context;
import android.text.InputType;
import android.view.Gravity;
import android.view.inputmethod.EditorInfo;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/** The sheet from the bottom edge where one votes: the options scroll, and the Vote button stays under them. */
final class PollSheet extends LinearLayout {
    static final String SEVERAL = "Select one or more";

    /** Everything that changes with a mark or a vote. */
    final LinearLayout options;
    final Button vote;
    /** The words of an option to add. In sight once "Add option" is pressed. */
    final EditText added;
    private final LinearLayout adding;
    private final TextView add, total;
    private final Palette palette;
    private final PollFlow flow;
    private final PollChoice.Faces faces;
    private final int accent;
    private final String thread;
    private final List<PollChoice> shown = new ArrayList<>();
    /** Options whose voters are listed. */
    private final Set<Long> listed = new HashSet<>();
    private Polls.Poll poll;

    /** {@code sent} runs once a vote is on its way, and {@code writes} when the field for an option comes or goes. */
    PollSheet(Context context, Palette palette, String thread, Polls.Poll poll, PollFlow flow, PollChoice.Faces faces,
            int accent, Runnable sent, java.util.function.BiConsumer<EditText, Boolean> writes) {
        super(context);
        this.palette = palette;
        this.thread = thread;
        this.poll = poll;
        this.flow = flow;
        this.faces = faces;
        this.accent = accent;
        setOrientation(VERTICAL);
        int side = dp(20);
        TextView question = PollCard.question(context, palette, poll.title(), 18);
        question.setPadding(side, side, side, 0);
        ScreenParts.heading(question);
        addView(question, new LayoutParams(-1, -2));
        total = PollCard.text(context, "", 14, palette.secondary);
        total.setPadding(side, dp(2), side, dp(8));
        addView(total, new LayoutParams(-1, -2));

        LinearLayout inner = new LinearLayout(context);
        inner.setOrientation(VERTICAL);
        inner.setPadding(side, 0, side, 0);
        options = new LinearLayout(context);
        options.setOrientation(VERTICAL);
        inner.addView(options, new LayoutParams(-1, -2));
        add = press("Add option", () -> write(true, writes));
        inner.addView(add, new LayoutParams(-1, -2));
        adding = new LinearLayout(context);
        adding.setGravity(Gravity.CENTER_VERTICAL);
        added = new EditText(context);
        added.setHint("Option");
        added.setTextSize(16);
        added.setTextColor(palette.ink);
        added.setHintTextColor(palette.muted);
        added.setSingleLine(true);
        added.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
        added.setImeOptions(EditorInfo.IME_ACTION_DONE);
        added.setMinHeight(dp(48));
        adding.addView(added, new LayoutParams(0, -2, 1));
        Runnable send = () -> flow.add(thread, this.poll, added.getText().toString(), () -> write(false, writes));
        added.setOnEditorActionListener((view, action, key) -> {
            send.run();
            return true;
        });
        TextView done = press("Add", send);
        done.setPadding(dp(16), 0, 0, 0);
        adding.addView(done, new LayoutParams(-2, -2));
        adding.setVisibility(GONE);
        inner.addView(adding, new LayoutParams(-1, -2));
        ScrollView scroll = new ScrollView(context);
        scroll.addView(inner);
        // As high as the options, and lower only where the screen ends.
        addView(scroll, new LayoutParams(-1, -2, 1));

        vote = PollCard.button(context, palette, accent);
        vote.setOnClickListener(view -> {
            flow.vote(thread, this.poll);
            if (flow.sending(this.poll.id)) sent.run();
        });
        LayoutParams under = new LayoutParams(-1, -2);
        under.setMarginStart(side);
        under.setMarginEnd(side);
        under.topMargin = dp(8);
        under.bottomMargin = dp(16);
        addView(vote, under);
        render();
    }

    private int dp(int n) { return PollCard.dp(getContext(), n); }

    long poll() { return poll.id; }

    /** Some of the chat stays in sight above a long poll. */
    @Override protected void onMeasure(int width, int height) {
        int limit = Math.round(getResources().getDisplayMetrics().heightPixels * 0.88f);
        if (MeasureSpec.getMode(height) != MeasureSpec.EXACTLY
                && (MeasureSpec.getMode(height) == MeasureSpec.UNSPECIFIED || MeasureSpec.getSize(height) > limit)) {
            height = MeasureSpec.makeMeasureSpec(limit, MeasureSpec.AT_MOST);
        }
        super.onMeasure(width, height);
    }

    private TextView press(String label, Runnable pressed) {
        TextView button = new TextView(getContext()) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        button.setText(label);
        button.setTextSize(15);
        button.setTextColor(palette.link);
        button.setGravity(Gravity.CENTER_VERTICAL);
        button.setMinHeight(dp(48));
        button.setFocusable(true);
        button.setOnClickListener(view -> pressed.run());
        return button;
    }

    private void write(boolean on, java.util.function.BiConsumer<EditText, Boolean> writes) {
        if (!on) added.setText("");
        adding.setVisibility(on ? VISIBLE : GONE);
        writes.accept(added, on);
        render();
    }

    /** Takes newer votes or options of the same poll. */
    void show(Polls.Poll newer) {
        poll = newer;
        render();
    }

    void release() {
        for (PollChoice row : shown) row.release();
        shown.clear();
    }

    void render() {
        release();
        options.removeAllViews();
        int people = poll.people();
        total.setText(people == 0 ? SEVERAL : Polls.voted(people) + " · " + SEVERAL);
        Set<Long> marked = flow.selection(poll);
        boolean sending = flow.sending(poll.id);
        for (Polls.Choice choice : poll.choices) {
            boolean on = marked.contains(choice.id);
            int share = Polls.share(choice.votes, people);
            PollChoice row = new PollChoice(getContext(), palette, choice, share, share, on, thread, faces, accent);
            row.setSelected(on);
            row.setFocusable(true);
            row.setEnabled(!sending);
            row.setOnClickListener(view -> flow.toggle(poll, choice.id));
            row.asks(choice, () -> {
                if (!listed.remove(choice.id)) listed.add(choice.id);
                render();
            });
            shown.add(row);
            options.addView(row, new LayoutParams(-1, -2));
            if (listed.contains(choice.id)) voters(choice);
        }
        add.setVisibility(adding.getVisibility() == VISIBLE || poll.choices.size() >= Polls.MAX_OPTIONS ? GONE : VISIBLE);
        boolean ready = flow.canVote(poll);
        vote.setText(sending ? PollFlow.SENDING : PollCard.label(poll));
        vote.setEnabled(ready);
        vote.setBackground(PollCard.rounded(getContext(), ready ? accent : PollChoice.faint(palette.ink), 24));
        vote.setTextColor(ready ? palette.inkOn(accent) : palette.secondary);
    }

    /** Who voted for an option, under it. */
    private void voters(Polls.Choice choice) {
        for (int i = 0; i < choice.voters.size(); i++) {
            LinearLayout person = new LinearLayout(getContext());
            person.setGravity(Gravity.CENTER_VERTICAL);
            person.setPaddingRelative(dp(32), dp(4), 0, dp(4));
            TextView face = PollChoice.face(getContext(), 12);
            faces.show(face, choice.voterIds.get(i), choice.voters.get(i), thread);
            person.addView(face, new LayoutParams(dp(28), dp(28)));
            LayoutParams beside = new LayoutParams(0, -2, 1);
            beside.setMarginStart(dp(12));
            person.addView(PollCard.text(getContext(), choice.voters.get(i), 15, palette.ink), beside);
            options.addView(person, new LayoutParams(-1, -2));
        }
        int more = choice.votes - choice.voters.size();
        if (more > 0) {
            TextView rest = PollCard.text(getContext(), "and " + more + " more", 14, palette.secondary);
            rest.setPaddingRelative(dp(32), dp(4), 0, dp(8));
            options.addView(rest, new LayoutParams(-1, -2));
        }
    }
}
