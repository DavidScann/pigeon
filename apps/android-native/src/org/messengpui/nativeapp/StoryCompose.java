package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.GradientDrawable;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewTreeObserver;
import android.view.Window;
import android.view.WindowManager;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.Executor;

/**
 * What the person puts up themselves: a note, or a photo in their story. Both say who will see it before anything
 * is sent, and neither can be sent before that is known. Main thread.
 */
final class StoryCompose {
    interface Host {
        long handle();
        void note(String text);
        /** Something was put up, or may have been. */
        void changed();
        /** The account itself, or null before it was read. */
        Stories.Person me();
        void face(TextView view, String person);
        /** This note is on its way. */
        void sent(String text, SongPicker.Song song);
        /** It did not go. */
        void failed();
    }

    private final Activity activity;
    private final Palette palette;
    private final Executor worker;
    private final Host host;
    private Dialog open;
    private SongPicker picker;
    /** Whom a note went to by itself when it was last asked. Asked again each time, and shown before it is used. */
    private String usual;

    StoryCompose(Activity activity, Palette palette, Executor worker, Host host) {
        this.activity = activity;
        this.palette = palette;
        this.worker = worker;
        this.host = host;
    }

    boolean showing() { return open != null; }

    void dismiss() {
        if (picker != null) picker.dismiss();
        if (open != null) open.dismiss();
    }

    private int dp(int n) { return ScreenParts.dp(activity, n); }

    private void opened(Dialog dialog) {
        open = dialog;
        LockGate.guard(dialog.getWindow());
        dialog.setOnDismissListener(d -> { if (open == dialog) open = null; });
    }

    /** What to do from the own picture in the row. {@code view} is null with nothing up. */
    void choose(Runnable view, Runnable photo) {
        LinearLayout sheet = new LinearLayout(activity);
        sheet.setOrientation(LinearLayout.VERTICAL);
        sheet.setPadding(0, dp(8), 0, dp(12));
        if (view != null) sheet.addView(row("View", view));
        sheet.addView(row("New note", this::write));
        sheet.addView(row("Add to story", photo));
        opened(AttachSheet.show(activity, palette, activity.getResources().getDisplayMetrics().density, sheet));
    }

    private View row(String label, Runnable action) {
        TextView row = new TextView(activity) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        ScreenParts.touchable(row);
        row.setText(label);
        row.setTextSize(16);
        row.setTextColor(palette.ink);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(dp(16), 0, dp(16), 0);
        row.setMinHeight(dp(56));
        row.setFocusable(true);
        row.setOnClickListener(v -> {
            dismiss();
            action.run();
        });
        return row;
    }

    private TextView pill(String label) {
        TextView view = new TextView(activity) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        view.setText(label);
        view.setTextSize(14);
        view.setTextColor(palette.ink);
        view.setGravity(Gravity.CENTER);
        view.setPadding(dp(16), 0, dp(16), 0);
        GradientDrawable ground = new GradientDrawable();
        ground.setCornerRadius(dp(24));
        ground.setColor(palette.surface);
        view.setBackground(new android.graphics.drawable.RippleDrawable(ColorStateList.valueOf(palette.divider), ground, null));
        view.setFocusable(true);
        return view;
    }

    private View face(Stories.Person me) {
        TextView face = ScreenParts.text(activity, me == null ? "" : NativeInboxAdapter.initial(me.name), 40, Color.WHITE);
        ScreenParts.inCenter(face);
        GradientDrawable ground = new GradientDrawable();
        ground.setCornerRadius(dp(56));
        ground.setColor(me == null ? palette.surface : NativeInboxAdapter.avatarColor(me.id));
        face.setBackground(ground);
        face.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        if (me != null) host.face(face, me.face());
        return face;
    }

    private void cover(SongPicker.Song song, Dialog dialog, NoteStage stage) {
        worker.execute(() -> {
            android.graphics.Bitmap picture = null;
            try {
                byte[] bytes = NativeStories.coverNative(host.handle(), song.id);
                picture = bytes == null ? null : WebChatTools.sample(bytes, dp(48));
            } catch (RuntimeException | LinkageError | OutOfMemoryError failed) { /* It goes without. */ }
            android.graphics.Bitmap got = picture;
            activity.runOnUiThread(() -> { if (open == dialog) stage.cover(got); });
        });
    }

    private Button button(String label) {
        Button button = new Button(activity);
        button.setText(label);
        button.setAllCaps(false);
        button.setTextSize(16);
        button.setTextColor(Color.WHITE);
        button.setStateListAnimator(null);
        GradientDrawable pill = new GradientDrawable();
        pill.setCornerRadius(dp(24));
        pill.setColor(new ColorStateList(new int[][] {{-android.R.attr.state_enabled}, {}},
                new int[] {0xff8a8d91, palette.outgoing}));
        button.setBackground(pill);
        button.setMinHeight(dp(48));
        return button;
    }

    void write() { write("", null); }

    /** {@code words} and {@code tune} are ones that did not go. */
    private void write(String words, SongPicker.Song tune) {
        LinearLayout sheet = new LinearLayout(activity);
        sheet.setOrientation(LinearLayout.VERTICAL);
        sheet.setPadding(dp(16), dp(24), dp(16), dp(16));
        Stories.Person me = host.me();
        NoteStage stage = new NoteStage(activity, palette, me == null ? palette.link : NativeInboxAdapter.avatarColor(me.id), face(me));
        // Written where it will stand.
        EditText box = new EditText(activity);
        box.setHint("Share a note…");
        box.setTextSize(22);
        box.setTextColor(palette.ink);
        box.setHintTextColor(palette.muted);
        box.setSaveEnabled(false);
        box.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        box.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT);
        box.setMaxLines(3);
        box.setHorizontallyScrolling(false);
        box.setFilters(new InputFilter[] {new InputFilter.LengthFilter(Stories.NOTE_LIMIT)});
        box.setBackground(null);
        box.setPadding(dp(4), dp(4), dp(4), dp(4));
        ScreenParts.inCenter(box);
        box.setMinimumWidth(dp(160));
        box.setMinHeight(dp(48));
        stage.paper.addView(box, new LinearLayout.LayoutParams(-2, -2));
        LinearLayout.LayoutParams over = new LinearLayout.LayoutParams(-2, -2);
        over.gravity = Gravity.CENTER_HORIZONTAL;
        sheet.addView(stage, over);
        NoteStage.unclipped(sheet);
        TextView count = ScreenParts.text(activity, "", 12, palette.muted);
        ScreenParts.inCenter(count);
        sheet.addView(count, new LinearLayout.LayoutParams(-1, -2));

        LinearLayout choices = new LinearLayout(activity);
        choices.setGravity(Gravity.CENTER);
        TextView add = pill("");
        choices.addView(add, new LinearLayout.LayoutParams(-2, dp(48)));
        TextView change = pill("…");
        change.setEnabled(false);
        LinearLayout.LayoutParams beside = new LinearLayout.LayoutParams(-2, dp(48));
        beside.setMarginStart(dp(8));
        choices.addView(change, beside);
        LinearLayout.LayoutParams row = new LinearLayout.LayoutParams(-1, -2);
        row.topMargin = dp(8);
        row.bottomMargin = dp(16);
        sheet.addView(choices, row);
        TextView without = ScreenParts.text(activity, "✕", 16, palette.muted);
        ScreenParts.inCenter(without);
        without.setContentDescription("Remove music");
        without.setFocusable(true);
        Button share = button("Share");
        share.setEnabled(false);
        sheet.addView(share, new LinearLayout.LayoutParams(-1, dp(48)));

        Dialog dialog = AttachSheet.show(activity, palette, activity.getResources().getDisplayMetrics().density, sheet);
        opened(dialog);
        dialog.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE
                | WindowManager.LayoutParams.SOFT_INPUT_STATE_VISIBLE);
        box.requestFocus();
        // The keyboard comes only to a window that has the focus, which this one gets after it has slid in.
        Runnable raise = () -> {
            InputMethodManager keyboard = (InputMethodManager) activity.getSystemService(Context.INPUT_METHOD_SERVICE);
            if (open == dialog && keyboard != null) keyboard.showSoftInput(box, 0);
        };
        box.getViewTreeObserver().addOnWindowFocusChangeListener(new ViewTreeObserver.OnWindowFocusChangeListener() {
            private boolean done;
            @Override public void onWindowFocusChanged(boolean focused) {
                if (!focused || done) return;
                done = true;
                box.postDelayed(raise, 100);
            }
        });
        String[] audience = {null, null};
        SongPicker.Song[] song = {tune};
        Runnable refresh = () -> {
            // Said once it matters.
            int left = Stories.NOTE_LIMIT - box.length();
            count.setText(left > 15 ? "" : String.valueOf(left));
            count.setContentDescription(left > 15 ? null : left + " characters left");
            share.setEnabled(audience[0] != null && (song[0] != null || !box.getText().toString().trim().isEmpty()));
            add.setText(song[0] == null ? "♪ Add music" : "♪ Change music");
            if (audience[0] == null) return;
            change.setEnabled(true);
            change.setText((audience[0].equals("PUBLIC") ? "Anyone" : audience[0].equals("CUSTOM") ? "Custom" : Stories.audience(audience[0])) + " ▾");
            change.setContentDescription("Who can see your note for 24 hours: " + Stories.audience(audience[0]));
        };
        Runnable tuned = () -> {
            SongPicker.Song now = song[0];
            LinearLayout line = stage.song(now == null ? "" : now.title, now == null ? "" : now.artist, without);
            if (line != null) {
                stage.mark.still();
                cover(now, dialog, stage);
            }
            stage.nod();
            refresh.run();
        };
        if (tune != null) tuned.run();
        stage.enter();
        box.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void onTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void afterTextChanged(Editable s) { refresh.run(); }
        });
        add.setOnClickListener(v -> {
            if (picker != null) return;
            picker = new SongPicker(activity, palette, host::handle, host::note, chosen -> {
                song[0] = chosen;
                tuned.run();
            }, () -> picker = null);
        });
        without.setOnClickListener(v -> {
            song[0] = null;
            tuned.run();
        });
        change.setOnClickListener(v -> {
            List<String> codes = new ArrayList<>(Arrays.asList("CONTACTS", "FRIENDS", "PUBLIC"));
            if ("CUSTOM".equals(audience[1])) codes.add("CUSTOM");
            String[] names = new String[codes.size()];
            for (int i = 0; i < names.length; i++) names[i] = Stories.audience(codes.get(i));
            AlertDialog chooser = new ChatQuestion(activity).setTitle("Who can see your note?")
                    .setSingleChoiceItems(names, codes.indexOf(audience[0]), (d, i) -> {
                        audience[0] = codes.get(i);
                        refresh.run();
                        d.dismiss();
                    }).setNegativeButton("Cancel", null).create();
            chooser.show();
        });
        if (usual != null) audience[0] = audience[1] = usual;
        box.setText(words);
        box.setSelection(box.length());
        long handle = host.handle();
        worker.execute(() -> {
            String found = null;
            try { found = NativeStories.noteAudienceNative(handle); }
            catch (RuntimeException | LinkageError failed) { /* Said below. */ }
            String code = found;
            activity.runOnUiThread(() -> {
                if (code != null) usual = code;
                if (open != dialog || code == null && audience[0] != null) return;
                if (code == null) {
                    host.note("Couldn’t load who can see your note.");
                    return;
                }
                // What the person chose meanwhile stays.
                if (audience[0] == null || audience[0].equals(audience[1])) audience[0] = code;
                audience[1] = code;
                refresh.run();
            });
        });
        share.setOnClickListener(v -> {
            String text = box.getText().toString().trim(), to = audience[0];
            SongPicker.Song with = song[0];
            // It stands in the row at once and is sent from there.
            dismiss();
            host.sent(text, with);
            worker.execute(() -> {
                int done = made(() -> NativeStories.newNoteNative(host.handle(), text, to,
                        with == null ? null : with.id, with == null ? 0 : with.from));
                activity.runOnUiThread(() -> {
                    if (done == NativeStories.NOT_DONE) {
                        host.note("Couldn’t share your note");
                        host.failed();
                        if (open == null && !activity.isFinishing() && !activity.isDestroyed()) write(text, with);
                        return;
                    }
                    if (done != NativeStories.DONE) host.note("Couldn’t confirm that your note was shared");
                    host.changed();
                });
            });
        });
    }

    /** Shows a picked photo as it will look, and who will see it. */
    void photo(byte[] raw) {
        worker.execute(() -> {
            StoryPhoto page = null;
            try { page = raw == null ? null : StoryPhoto.page(raw); }
            catch (RuntimeException | OutOfMemoryError unreadable) { /* Said below. */ }
            if (raw != null) Arrays.fill(raw, (byte) 0);
            StoryPhoto made = page;
            activity.runOnUiThread(() -> {
                if (activity.isFinishing() || activity.isDestroyed()) return;
                if (made == null) host.note("Choose a readable picture up to 8 MB");
                else preview(made);
            });
        });
    }

    private void preview(StoryPhoto page) {
        dismiss();
        Dialog dialog = new Dialog(activity, android.R.style.Theme_Material_NoActionBar);
        Window window = dialog.getWindow();
        window.setBackgroundDrawable(new ColorDrawable(Color.BLACK));
        opened(dialog);
        LinearLayout root = new LinearLayout(activity);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setFitsSystemWindows(true);
        FrameLayout stage = new FrameLayout(activity);
        ImageView image = new ImageView(activity);
        image.setScaleType(ImageView.ScaleType.FIT_CENTER);
        image.setImageBitmap(page.shown);
        image.setContentDescription("Your photo");
        stage.addView(image, new FrameLayout.LayoutParams(-1, -1));
        TextView close = ScreenParts.text(activity, "✕", 22, Color.WHITE);
        ScreenParts.inCenter(close);
        close.setContentDescription("Close");
        close.setFocusable(true);
        close.setShadowLayer(dp(4), 0, 0, Color.BLACK);
        close.setOnClickListener(v -> dialog.dismiss());
        stage.addView(close, new FrameLayout.LayoutParams(dp(48), dp(48), Gravity.TOP | Gravity.START));
        root.addView(stage, new LinearLayout.LayoutParams(-1, 0, 1));
        LinearLayout foot = new LinearLayout(activity);
        foot.setOrientation(LinearLayout.VERTICAL);
        foot.setPadding(dp(16), dp(12), dp(16), dp(16));
        TextView who = ScreenParts.text(activity, "Loading…", 14, 0xffd0d2d6);
        who.setPadding(0, 0, 0, dp(12));
        foot.addView(who, new LinearLayout.LayoutParams(-1, -2));
        Button share = button("Add to story");
        share.setEnabled(false);
        foot.addView(share, new LinearLayout.LayoutParams(-1, dp(48)));
        root.addView(foot, new LinearLayout.LayoutParams(-1, -2));
        dialog.setContentView(root);
        dialog.show();
        window.setLayout(-1, -1);
        long handle = host.handle();
        worker.execute(() -> {
            String[] found = null;
            try { found = NativeStories.audienceNative(handle); }
            catch (RuntimeException | LinkageError failed) { /* Said below. */ }
            String[] audience = found;
            activity.runOnUiThread(() -> {
                if (open != dialog) return;
                if (audience == null || audience.length != 2) {
                    who.setText("Couldn’t load who can see your story.");
                    return;
                }
                who.setText(audience[0] + (audience[1].isEmpty() ? "" : " · " + audience[1])
                        + "\nYour story will be visible for 24 hours on Facebook and Messenger.");
                share.setEnabled(true);
            });
        });
        share.setOnClickListener(v -> {
            share.setEnabled(false);
            share.setText("Sharing…");
            worker.execute(() -> {
                int done = made(() -> NativeStories.newPhotoNative(host.handle(), page.jpeg));
                activity.runOnUiThread(() -> {
                    if (done == NativeStories.NOT_DONE) {
                        host.note("Couldn’t add to your story");
                        share.setText("Add to story");
                        share.setEnabled(true);
                        return;
                    }
                    host.note(done == NativeStories.DONE ? "Added to your story"
                            : "Couldn’t confirm that it was added to your story");
                    if (open == dialog) dismiss();
                    host.changed();
                });
            });
        });
    }

    interface Change { int run(); }

    /** On a worker. What fails on the way is not known. */
    static int made(Change change) {
        try { return change.run(); }
        catch (RuntimeException | LinkageError failed) { return NativeStories.UNKNOWN; }
    }
}
