package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.content.Context;
import android.graphics.Typeface;
import android.view.Gravity;
import android.widget.TextView;
import java.util.function.BiConsumer;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.text.InputType;
import android.view.View;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.view.WindowManager;
import android.view.inputmethod.InputMethodManager;
import android.widget.Toast;
import java.util.ArrayList;
import java.util.List;
import java.util.WeakHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.LongConsumer;

/** Poll cards, the "Create a poll" form, and the running session behind {@link PollFlow}. */
final class PollActions implements PollFlow.Port, PollFlow.Screen {
    private final Activity activity;
    private final String account;
    private final Palette palette;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    /** Cards that may be on screen. A recycled one drops out on its own. */
    private final WeakHashMap<PollCard, Boolean> cards = new WeakHashMap<>();
    private final PollFlow flow;
    private Dialog form, question, sheet;
    /** What {@link #sheet} shows while it is open, or null. */
    private PollSheet opened;
    private long requestedOn;
    private boolean disposed;

    PollActions(Activity activity, String account, Palette palette) {
        this.activity = activity;
        this.account = account;
        this.palette = palette;
        this.flow = new PollFlow(this, new NewMessageFlow.Timer() {
            public long now() { return SystemClock.elapsedRealtime(); }
            public void post(Runnable task, long delayMs) { main.postDelayed(task, delayMs); }
            public void cancel(Runnable task) { main.removeCallbacks(task); }
        }, this);
    }

    /** The card for a history row's poll, or null to keep the plain line. */
    View card(String thread, String[] row, PollChoice.Faces faces, int accent) {
        Polls.Poll poll = Polls.parse(row);
        if (poll == null || !usable()) return null;
        PollCard card = new PollCard(activity, palette, thread, poll, flow, faces, accent,
                () -> open(thread, poll, faces, accent));
        cards.put(card, Boolean.TRUE);
        // A vote or an option of someone else comes as a new row, also while the sheet is open.
        if (opened != null && opened.poll() == poll.id) opened.show(poll);
        return card;
    }

    /** The sheet where one votes. */
    private void open(String thread, Polls.Poll poll, PollChoice.Faces faces, int accent) {
        if (!usable() || flow.sending(poll.id) || opened != null) return;
        PollSheet all = new PollSheet(activity, palette, thread, poll, flow, faces, accent, () -> dismiss(sheet),
                (field, on) -> {
                    InputMethodManager keyboard = activity.getSystemService(InputMethodManager.class);
                    if (!on) keyboard.hideSoftInputFromWindow(field.getWindowToken(), 0);
                    else if (field.requestFocus()) keyboard.showSoftInput(field, 0);
                });
        Dialog next = AttachSheet.showWhole(activity, palette, activity.getResources().getDisplayMetrics().density, all);
        next.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        FullScreen.underNavigation(next.getWindow(), palette);
        next.setOnDismissListener(gone -> {
            all.release();
            opened = null;
            flow.left(all.poll());
        });
        sheet = next;
        opened = all;
    }

    /** Who voted for one option, in a sheet from the bottom edge. {@code picture} draws a person's saved picture. */
    void showVoters(Polls.Choice choice, BiConsumer<TextView, String> picture) {
        if (!usable()) return;
        LinearLayout list = new LinearLayout(activity);
        list.setOrientation(LinearLayout.VERTICAL);
        int side = ScreenParts.dp(activity, 16), half = side / 2;
        list.setPadding(0, half, 0, half);
        TextView title = ScreenParts.text(activity, choice.text, 16, palette.ink);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        title.setPadding(side, half, side, 0);
        ScreenParts.heading(title);
        list.addView(title, new LinearLayout.LayoutParams(-1, -2));
        TextView count = ScreenParts.text(activity, Polls.count(choice.votes), 14, palette.muted);
        count.setPadding(side, 0, side, half);
        list.addView(count, new LinearLayout.LayoutParams(-1, -2));
        for (int i = 0; i < choice.voters.size(); i++) {
            LinearLayout row = new LinearLayout(activity);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setMinimumHeight(ScreenParts.dp(activity, 56));
            row.setPadding(side, half, side, half);
            TextView circle = new TextView(activity);
            circle.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            InitialDrawable.fill(circle, choice.voterIds.get(i), choice.voters.get(i));
            picture.accept(circle, choice.voterIds.get(i));
            int size = ScreenParts.dp(activity, 40);
            row.addView(circle, new LinearLayout.LayoutParams(size, size));
            LinearLayout.LayoutParams beside = new LinearLayout.LayoutParams(0, -2, 1);
            beside.setMarginStart(side);
            row.addView(ScreenParts.text(activity, choice.voters.get(i), 16, palette.ink), beside);
            list.addView(row, new LinearLayout.LayoutParams(-1, -2));
        }
        int more = choice.votes - choice.voters.size();
        if (more > 0) {
            TextView rest = ScreenParts.text(activity, "and " + more + " more", 14, palette.muted);
            rest.setPadding(side, half, side, half);
            list.addView(rest, new LinearLayout.LayoutParams(-1, -2));
        }
        dismiss(question);
        question = AttachSheet.show(activity, palette, activity.getResources().getDisplayMetrics().density, list);
        FullScreen.underNavigation(question.getWindow(), palette);
    }

    /** The form for a new poll in this chat. */
    void create(String thread) {
        if (!usable() || !flow.offer()) return;
        int pad = Math.round(activity.getResources().getDisplayMetrics().density * 20);
        LinearLayout column = new LinearLayout(activity);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setPadding(pad, pad / 2, pad, 0);
        EditText asked = field("Question");
        column.addView(asked);
        LinearLayout choices = new LinearLayout(activity);
        choices.setOrientation(LinearLayout.VERTICAL);
        column.addView(choices);
        List<EditText> options = new ArrayList<>();
        Button more = new Button(activity);
        more.setText("Add option");
        more.setAllCaps(false);
        Runnable add = () -> {
            EditText option = field("Option " + (options.size() + 1));
            options.add(option);
            choices.addView(option);
            more.setEnabled(options.size() < Polls.MAX_OPTIONS);
        };
        for (int i = 0; i < Polls.MIN_OPTIONS; i++) add.run();
        more.setOnClickListener(view -> {
            if (options.size() < Polls.MAX_OPTIONS) add.run();
        });
        column.addView(more);
        ScrollView scroll = new ScrollView(activity);
        scroll.addView(column);
        AlertDialog next = new ChatQuestion(activity).setTitle("Create a poll").setView(scroll)
                .setPositiveButton("Create", null).setNegativeButton("Cancel", null).create();
        // Set after showing, so that a mistake does not close the form and lose what was typed.
        next.setOnShowListener(shown -> next.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
            if (!usable()) return;
            String text = asked.getText().toString();
            List<String> typed = new ArrayList<>();
            for (EditText option : options) typed.add(option.getText().toString());
            String problem = Polls.problem(text, typed);
            if (problem != null) status(problem);
            else flow.create(PollFlow.Command.create(thread, text, typed), () -> dismiss(next));
        }));
        dismiss(form);
        form = next;
        next.show();
    }

    private EditText field(String hint) {
        EditText field = new EditText(activity);
        field.setHint(hint);
        field.setSingleLine(true);
        field.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
        return field;
    }

    private void ask(Dialog next) {
        dismiss(question);
        question = next;
        next.show();
    }

    private static void dismiss(Dialog dialog) {
        if (dialog != null && dialog.isShowing()) dialog.dismiss();
    }

    private boolean usable() {
        return !disposed && !activity.isFinishing() && !activity.isDestroyed() && !MessengerSyncState.signingOut;
    }

    void dispose() {
        disposed = true;
        flow.close();
        dismiss(question);
        dismiss(form);
        dismiss(sheet);
        cards.clear();
        worker.shutdownNow();
    }

    // PollFlow.Screen

    @Override public void confirm(PollFlow.Command command, Runnable yes, Runnable no) {
        if (!usable()) {
            no.run();
            return;
        }
        StringBuilder message = new StringBuilder("Everyone in this chat will see it.\n\n").append(command.question);
        for (String option : command.options) message.append("\n• ").append(option);
        AlertDialog next = new ChatQuestion(activity).setTitle("Create this poll?").setMessage(message)
                .setPositiveButton("Create", (d, which) -> yes.run()).setNegativeButton("Cancel", null).create();
        next.setOnDismissListener(d -> no.run());
        ask(next);
    }

    @Override public void status(String text) {
        if (usable()) Toast.makeText(activity, text, Toast.LENGTH_LONG).show();
    }

    @Override public void changed() {
        if (!usable()) return;
        for (PollCard card : new ArrayList<>(cards.keySet())) card.render();
        if (opened != null) opened.render();
    }

    // PollFlow.Port

    private long handle() {
        MessengerSyncState.Snapshot now = MessengerSyncState.get();
        return !MessengerSyncState.signingOut && account.equals(now.account) ? now.handle : 0;
    }

    @Override public boolean online() {
        return handle() != 0 && MessengerSyncState.get().canSend(NativeSendFlow.Kind.PLAIN);
    }

    @Override public boolean sendingAllowed() {
        return NativeSendSetting.allowed(NativeSendSetting.of(activity.getSharedPreferences(
                MessengerSyncService.PREFERENCES, Context.MODE_PRIVATE)), account);
    }

    @Override public void request(PollFlow.Command command, LongConsumer done) {
        long session = handle();
        requestedOn = session;
        if (session == 0) {
            done.accept(0);
            return;
        }
        try {
            worker.execute(() -> {
                long queued = 0;
                try {
                    // Another account or a sign-out since the press sends nothing.
                    if (handle() == session && sendingAllowed()) {
                        queued = command.isVote()
                                ? NativePolls.voteNative(session, command.thread, command.poll, command.selected)
                                : command.isAdd()
                                ? NativePolls.addOptionNative(session, command.thread, command.poll, command.added)
                                : NativePolls.createNative(session, command.thread, command.question,
                                        command.options);
                    }
                } catch (RuntimeException | LinkageError unavailable) {
                    queued = 0;
                }
                long request = queued;
                main.post(() -> { if (usable()) done.accept(request); });
            });
        } catch (RejectedExecutionException closing) {
            // The screen is gone.
        }
    }

    /** Request numbers restart with each session, so a state is only read from the one that was asked. */
    @Override public String state(long request) {
        if (requestedOn == 0 || handle() != requestedOn) return "absent";
        try { return NativePolls.stateNative(requestedOn, request); }
        catch (RuntimeException | LinkageError unavailable) { return "absent"; }
    }
}
