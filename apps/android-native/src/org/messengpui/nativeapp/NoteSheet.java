package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextUtils;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.WindowManager;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.concurrent.Executor;

/**
 * One person's note as a sheet over the chat list: what it says over their picture, its song, which plays at once,
 * and an answer. The account's own can be deleted or replaced. Main thread.
 */
final class NoteSheet {
    interface Host {
        long handle();
        void face(TextView view, String person);
        /** Whether "Allow sending" is on. */
        boolean sending();
        void note(String text);
        /** Opens the chat with this person. */
        void message(Stories.Person person);
        void answered(Stories.Card note);
        /** Writes another one in its place. */
        void write();
        void delete(Stories.Card note);
    }

    private final Activity activity;
    private final Palette palette;
    private final Executor worker;
    private final Host host;
    private final Stories.Person person;
    private final Stories.Card note;
    private final Dialog dialog;
    private TextView mark;
    private NoteSong song;
    private boolean loading, closed;

    static NoteSheet show(Activity activity, Palette palette, Stories.Person person, Executor worker, Host host, Runnable closed) {
        return new NoteSheet(activity, palette, person, worker, host, closed);
    }

    private NoteSheet(Activity activity, Palette palette, Stories.Person person, Executor worker, Host host, Runnable done) {
        this.activity = activity;
        this.palette = palette;
        this.person = person;
        this.worker = worker;
        this.host = host;
        note = person.noteCard();
        LinearLayout sheet = new LinearLayout(activity);
        sheet.setOrientation(LinearLayout.VERTICAL);
        sheet.setPadding(dp(16), dp(16), dp(16), dp(16));
        sheet.addView(heading());
        View bubble = bubble();
        LinearLayout.LayoutParams over = new LinearLayout.LayoutParams(-2, -2);
        over.gravity = Gravity.CENTER_HORIZONTAL;
        over.topMargin = dp(24);
        sheet.addView(bubble, over);
        LinearLayout.LayoutParams large = new LinearLayout.LayoutParams(dp(112), dp(112));
        large.gravity = Gravity.CENTER_HORIZONTAL;
        large.topMargin = dp(8);
        large.bottomMargin = dp(24);
        sheet.addView(face(112, 40), large);
        dialog = AttachSheet.show(activity, palette, activity.getResources().getDisplayMetrics().density, sheet);
        LockGate.guard(dialog.getWindow());
        dialog.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE
                | WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN);
        dialog.setOnDismissListener(d -> {
            closed = true;
            if (song != null) song.close();
            done.run();
        });
        foot(sheet);
        // The box waits for a tap, so that the keyboard does not cover the note.
        sheet.setFocusableInTouchMode(true);
        sheet.setDefaultFocusHighlightEnabled(false);
        sheet.requestFocus();
        opened();
        if (note.from >= 0) listen();
    }

    void dismiss() { dialog.dismiss(); }

    private int dp(int n) { return ScreenParts.dp(activity, n); }

    private TextView face(int size, int letter) {
        TextView face = ScreenParts.text(activity, NativeInboxAdapter.initial(person.name), letter, 0xffffffff);
        ScreenParts.inCenter(face);
        GradientDrawable ground = new GradientDrawable();
        ground.setCornerRadius(dp(size) / 2f);
        ground.setColor(NativeInboxAdapter.avatarColor(person.id));
        face.setBackground(ground);
        face.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        host.face(face, person.face());
        return face;
    }

    private View heading() {
        LinearLayout who = new LinearLayout(activity);
        who.setGravity(Gravity.CENTER_VERTICAL);
        who.addView(face(40, 16), new LinearLayout.LayoutParams(dp(40), dp(40)));
        TextView name = ScreenParts.text(activity, person.name, 16, palette.ink);
        name.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        name.setSingleLine(true);
        name.setEllipsize(TextUtils.TruncateAt.END);
        name.setPadding(dp(12), 0, 0, 0);
        ScreenParts.heading(name);
        who.addView(name, new LinearLayout.LayoutParams(-2, -2, 1));
        TextView when = ScreenParts.text(activity, Stories.ago(note.at, System.currentTimeMillis() / 1000), 14, palette.muted);
        when.setPadding(dp(8), 0, 0, 0);
        who.addView(when, new LinearLayout.LayoutParams(-2, -2));
        return who;
    }

    private View bubble() {
        LinearLayout bubble = new LinearLayout(activity);
        bubble.setOrientation(LinearLayout.VERTICAL);
        bubble.setGravity(Gravity.CENTER);
        bubble.setPadding(dp(16), dp(12), dp(16), dp(12));
        GradientDrawable paper = new GradientDrawable();
        paper.setCornerRadius(dp(20));
        paper.setColor(palette.dark ? palette.surface : palette.background);
        paper.setStroke(Math.max(1, dp(1)), palette.divider);
        bubble.setBackground(paper);
        if (!note.text.isEmpty()) {
            TextView text = ScreenParts.text(activity, note.text, 22, palette.ink);
            ScreenParts.inCenter(text);
            text.setTextIsSelectable(false);
            bubble.addView(text, new LinearLayout.LayoutParams(-2, -2));
        }
        if (!note.title.isEmpty()) {
            LinearLayout line = new LinearLayout(activity) {
                @Override public CharSequence getAccessibilityClassName() {
                    return note.from >= 0 ? "android.widget.Button" : super.getAccessibilityClassName();
                }
            };
            line.setGravity(Gravity.CENTER_VERTICAL);
            line.setMinimumHeight(dp(48));
            mark = ScreenParts.text(activity, "♪", 16, palette.link);
            ScreenParts.inCenter(mark);
            line.addView(mark, new LinearLayout.LayoutParams(dp(32), -2));
            LinearLayout names = new LinearLayout(activity);
            names.setOrientation(LinearLayout.VERTICAL);
            TextView title = ScreenParts.text(activity, note.title, 16, palette.ink);
            title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
            title.setMaxLines(2);
            title.setEllipsize(TextUtils.TruncateAt.END);
            names.addView(title);
            if (!note.artist.isEmpty()) {
                TextView artist = ScreenParts.text(activity, note.artist, 14, palette.muted);
                artist.setSingleLine(true);
                artist.setEllipsize(TextUtils.TruncateAt.END);
                names.addView(artist);
            }
            line.addView(names, new LinearLayout.LayoutParams(-2, -2, 1));
            if (note.from >= 0) {
                line.setFocusable(true);
                line.setContentDescription("Play " + note.song());
                line.setOnClickListener(v -> {
                    if (song != null) song.toggle();
                    else listen();
                });
            } else line.setContentDescription(note.song());
            bubble.addView(line, new LinearLayout.LayoutParams(-2, -2));
        }
        return bubble;
    }

    private void listen() {
        if (loading || closed) return;
        loading = true;
        mark.setText("…");
        long handle = host.handle();
        worker.execute(() -> {
            byte[] bytes = null;
            try { bytes = NativeStories.fileNative(handle, note.id, false); }
            catch (RuntimeException | LinkageError failed) { /* Said below. */ }
            byte[] file = bytes;
            activity.runOnUiThread(() -> {
                loading = false;
                if (closed) return;
                if (file == null) {
                    silent();
                    return;
                }
                playing(false);
                song = new NoteSong(activity, file, note.from, this::playing, this::silent);
            });
        });
    }

    private void silent() {
        song = null;
        mark.setText("▶");
        host.note("Couldn’t play the song");
    }

    private void playing(boolean yes) {
        mark.setText(yes ? "❚❚" : "▶");
        ((View) mark.getParent()).setContentDescription((yes ? "Pause " : "Play ") + note.song());
    }

    private void foot(LinearLayout sheet) {
        LinearLayout foot = new LinearLayout(activity);
        foot.setGravity(Gravity.BOTTOM);
        sheet.addView(foot, new LinearLayout.LayoutParams(-1, -2));
        if (person.own) {
            // One still on its way has no number to delete it by.
            if (!host.sending() || note.id.isEmpty()) return;
            foot.addView(action("Delete", this::confirm), new LinearLayout.LayoutParams(0, dp(48), 1));
            LinearLayout.LayoutParams beside = new LinearLayout.LayoutParams(0, dp(48), 1);
            beside.setMarginStart(dp(8));
            foot.addView(action("New note", () -> {
                dismiss();
                host.write();
            }), beside);
            return;
        }
        if (!host.sending() || !note.answer || person.thread == null) {
            foot.addView(action("Send message", () -> {
                dismiss();
                host.message(person);
            }), new LinearLayout.LayoutParams(-1, dp(48)));
            return;
        }
        EditText box = new EditText(activity);
        ScreenParts.capsule(box, palette);
        box.setHint("Send message");
        box.setMaxLines(4);
        box.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
                | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT);
        box.setFilters(new InputFilter[] {new InputFilter.LengthFilter(2_000)});
        box.setSaveEnabled(false);
        box.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        foot.addView(box, new LinearLayout.LayoutParams(0, -2, 1));
        TextView send = ScreenParts.text(activity, "➤", 22, palette.link);
        ScreenParts.inCenter(send);
        send.setContentDescription("Send");
        send.setFocusable(true);
        send.setVisibility(View.GONE);
        send.setOnClickListener(v -> answer(box.getText().toString().trim()));
        foot.addView(send, new LinearLayout.LayoutParams(dp(48), dp(48)));
        box.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void onTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void afterTextChanged(Editable s) {
                send.setVisibility(s.toString().trim().isEmpty() ? View.GONE : View.VISIBLE);
            }
        });
    }

    private TextView action(String label, Runnable run) {
        TextView view = ScreenParts.text(activity, label, 16, palette.ink);
        ScreenParts.inCenter(view);
        GradientDrawable pill = new GradientDrawable();
        pill.setCornerRadius(dp(24));
        pill.setColor(palette.surface);
        view.setBackground(pill);
        view.setFocusable(true);
        view.setOnClickListener(v -> run.run());
        return view;
    }

    /** Sent once. The sheet goes at once; only what certainly did not go is said to have failed. */
    private void answer(String text) {
        if (text.isEmpty()) return;
        long handle = host.handle();
        dismiss();
        worker.execute(() -> {
            int done = StoryCompose.made(() -> NativeStories.replyNative(handle, note.id, person.thread, text, null, 0, 0));
            activity.runOnUiThread(() -> {
                if (done != NativeStories.NOT_DONE) host.answered(note);
                host.note(done == NativeStories.DONE ? "Reply sent" : done == NativeStories.NOT_DONE ? "Couldn’t send your reply"
                        : "Couldn’t confirm that your reply was sent");
            });
        });
    }

    private void confirm() {
        AlertDialog question = new ChatQuestion(activity).setTitle("Delete note")
                .setMessage("Are you sure you want to delete this note?").setNegativeButton("Cancel", null)
                .setPositiveButton("Delete", (d, i) -> {
                    dismiss();
                    host.delete(note);
                }).create();
        question.show();
    }

    private void opened() {
        if (note.seen || person.own) return;
        note.seen = true;
        long handle = host.handle();
        worker.execute(() -> {
            try { NativeStories.seenNative(handle, note.id); }
            catch (RuntimeException | LinkageError failed) { /* Stays unseen for its owner. */ }
        });
    }
}
