package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.graphics.Bitmap;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.media.AudioManager;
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
    private final NoteStage stage;
    private final SongMark mark;
    private SongShape shape;
    private NoteSong song;
    private boolean closed;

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
        stage = new NoteStage(activity, palette, NativeInboxAdapter.avatarColor(person.id), face(112, 40));
        mark = stage.mark;
        write();
        LinearLayout.LayoutParams over = new LinearLayout.LayoutParams(-2, -2);
        over.gravity = Gravity.CENTER_HORIZONTAL;
        over.topMargin = dp(16);
        over.bottomMargin = dp(8);
        sheet.addView(stage, over);
        NoteStage.unclipped(sheet);
        dialog = AttachSheet.show(activity, palette, activity.getResources().getDisplayMetrics().density, sheet);
        LockGate.guard(dialog.getWindow());
        dialog.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE
                | WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN);
        dialog.setVolumeControlStream(AudioManager.STREAM_MUSIC);
        dialog.setOnDismissListener(d -> {
            closed = true;
            quiet();
            if (song != null) song.close();
            done.run();
        });
        foot(sheet);
        // The box waits for a tap, so that the keyboard does not cover the note.
        sheet.setFocusableInTouchMode(true);
        sheet.setDefaultFocusHighlightEnabled(false);
        sheet.requestFocus();
        stage.enter();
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

    private void write() {
        if (!note.text.isEmpty()) {
            TextView text = ScreenParts.text(activity, note.text, 22, palette.ink);
            ScreenParts.inCenter(text);
            text.setTextIsSelectable(false);
            stage.paper.addView(text, new LinearLayout.LayoutParams(-2, -2));
        }
        View line = stage.song(note.title, note.artist, null);
        if (line == null) return;
        mark.still();
        line.setContentDescription(note.song());
        if (note.from < 0) return;
        line.setFocusable(true);
        line.setContentDescription("Play " + note.song());
        line.setOnClickListener(v -> {
            stage.nod();
            if (song != null) song.toggle();
            else listen();
        });
        long handle = host.handle();
        worker.execute(() -> {
            Bitmap picture = null;
            try {
                byte[] bytes = note.tune != null ? NativeStories.coverNative(handle, note.tune) : NativeStories.fileNative(handle, note.id, true);
                picture = bytes == null ? null : WebChatTools.sample(bytes, dp(48));
            } catch (RuntimeException | LinkageError | OutOfMemoryError failed) { /* It goes without. */ }
            Bitmap got = picture;
            activity.runOnUiThread(() -> { if (!closed) stage.cover(got); });
        });
    }

    private void quiet() {
        if (shape != null) shape.close();
        shape = null;
    }

    private void listen() {
        if (closed) return;
        long handle = host.handle();
        song = new NoteSong(activity, index -> NativeStories.pieceNative(handle, note.tune != null ? note.tune : note.id, note.tune != null, index), note.from, new NoteSong.Told() {
            @Override public void state(int state) {
                mark.show(state);
                ((View) mark.getParent()).setContentDescription(SongMark.says(state) + " " + note.song());
                if (state != NoteSong.PLAYING) stage.hear(null);
                else if (shape == null) shape = song.shape(activity, () -> {}, false);
            }
            @Override public void at(int ms) { stage.hear(shape == null ? null : shape.bands(ms)); }
            @Override public void failed() {
                song = null;
                quiet();
                state(NoteSong.PAUSED);
                host.note("Couldn’t play the song");
            }
        });
        if (NoteSong.muted(activity)) host.note("Media volume is off");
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
