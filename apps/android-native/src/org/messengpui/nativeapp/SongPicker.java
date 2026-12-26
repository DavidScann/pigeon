package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.graphics.Bitmap;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.media.AudioManager;
import android.text.Editable;
import android.text.InputType;
import android.text.TextUtils;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.Consumer;
import java.util.function.LongSupplier;

/** Picks a song for a note: the suggested ones or a search, then the part of it, which plays meanwhile. Main thread. */
final class SongPicker {
    static final class Song {
        final String id, section, title, artist;
        final int lasts;
        /** Where its best parts start, in milliseconds, the best first. */
        int[] points = {};
        /** Where the part starts, in milliseconds. */
        int from;

        Song(String id, int lasts, String section, String title, String artist) {
            this.id = id;
            this.lasts = lasts;
            this.section = section;
            this.title = title;
            this.artist = artist;
        }

        /** The last place a whole part fits. */
        int latest() { return Math.max(0, lasts - NoteSong.PART_MS); }
    }

    /** Implementation choice: how long typing rests before a search is asked for. */
    private static final long REST_MS = 350;

    private final Activity activity;
    private final Palette palette;
    private final LongSupplier handle;
    private final Consumer<String> note;
    private final Consumer<Song> chosen;
    /** Three, so that covers come beside each other and a search does not wait for all of them. */
    private final ExecutorService workers = Executors.newFixedThreadPool(3);
    /** Two, so that a search does not wait for the best parts of the songs before it. */
    private final ExecutorService asking = Executors.newFixedThreadPool(2);
    private final Dialog dialog;
    private final LinearLayout page, rows;
    private final View browse;
    private final EditText box;
    private View part;
    private NoteSong playing;
    /** Runs when the best parts of the songs have come while one is open. */
    private Runnable pointed = () -> {};
    private int turn;
    private boolean closed;

    static List<Song> read(String[] lines) {
        List<Song> found = new ArrayList<>();
        if (lines != null) for (String line : lines) {
            String[] at = line.split("\t", 5);
            if (at.length != 5) continue;
            try { found.add(new Song(at[0], Integer.parseInt(at[1]), at[2], at[3], at[4])); }
            catch (NumberFormatException unreadable) { /* Left out. */ }
        }
        return found;
    }

    /** The best parts by the number of their song. */
    static Map<String, int[]> points(String[] lines) {
        Map<String, int[]> found = new HashMap<>();
        if (lines != null) for (String line : lines) {
            String[] at = line.split("\t", 2);
            if (at.length != 2) continue;
            try { found.put(at[0], Arrays.stream(at[1].split(",")).mapToInt(Integer::parseInt).toArray()); }
            catch (NumberFormatException unreadable) { /* It goes without. */ }
        }
        return found;
    }

    static String clock(int ms) { return ms / 60_000 + ":" + (ms / 1_000 % 60 < 10 ? "0" : "") + ms / 1_000 % 60; }

    SongPicker(Activity activity, Palette palette, LongSupplier handle, Consumer<String> note, Consumer<Song> chosen, Runnable done) {
        this.activity = activity;
        this.palette = palette;
        this.handle = handle;
        this.note = note;
        this.chosen = chosen;
        page = new LinearLayout(activity);
        page.setOrientation(LinearLayout.VERTICAL);
        LinearLayout list = new LinearLayout(activity);
        list.setOrientation(LinearLayout.VERTICAL);
        browse = list;
        box = new EditText(activity);
        ScreenParts.capsule(box, palette);
        box.setHint("Search music or artists…");
        box.setSingleLine(true);
        box.setInputType(InputType.TYPE_CLASS_TEXT);
        box.setImeOptions(EditorInfo.IME_ACTION_SEARCH);
        box.setSaveEnabled(false);
        box.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        LinearLayout.LayoutParams top = new LinearLayout.LayoutParams(-1, -2);
        top.setMargins(dp(16), dp(16), dp(16), dp(8));
        list.addView(box, top);
        ScrollView scroll = new ScrollView(activity);
        rows = new LinearLayout(activity);
        rows.setOrientation(LinearLayout.VERTICAL);
        rows.setPadding(0, 0, 0, dp(16));
        scroll.addView(rows);
        list.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        page.addView(list, new LinearLayout.LayoutParams(-1, -1));

        dialog = new Dialog(activity) {
            @Override public void onBackPressed() {
                if (part != null) back();
                else super.onBackPressed();
            }
        };
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
        dialog.setContentView(page);
        Window window = dialog.getWindow();
        LockGate.guard(window);
        GradientDrawable ground = new GradientDrawable();
        ground.setColor(palette.background);
        float corner = dp(28);
        ground.setCornerRadii(new float[] {corner, corner, corner, corner, 0, 0, 0, 0});
        window.setBackgroundDrawable(ground);
        window.setGravity(Gravity.BOTTOM);
        window.setWindowAnimations(android.R.style.Animation_InputMethod);
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE
                | WindowManager.LayoutParams.SOFT_INPUT_STATE_HIDDEN);
        dialog.setVolumeControlStream(AudioManager.STREAM_MUSIC);
        dialog.setOnDismissListener(d -> {
            closed = true;
            quiet();
            workers.shutdownNow();
            asking.shutdownNow();
            done.run();
        });
        dialog.show();
        window.setLayout(ViewGroup.LayoutParams.MATCH_PARENT, activity.getResources().getDisplayMetrics().heightPixels * 3 / 4);
        // The suggestions are seen before the keyboard is.
        page.setFocusableInTouchMode(true);
        page.setDefaultFocusHighlightEnabled(false);
        page.requestFocus();
        box.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void onTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void afterTextChanged(Editable s) {
                int mine = ++turn;
                box.postDelayed(() -> { if (mine == turn) search(); }, REST_MS);
            }
        });
        box.setOnEditorActionListener((v, action, event) -> {
            search();
            keyboardAway();
            return true;
        });
        search();
    }

    void dismiss() { dialog.dismiss(); }

    private int dp(int n) { return ScreenParts.dp(activity, n); }

    private void keyboardAway() {
        InputMethodManager keyboard = activity.getSystemService(InputMethodManager.class);
        if (keyboard != null) keyboard.hideSoftInputFromWindow(box.getWindowToken(), 0);
    }

    private void search() {
        if (closed) return;
        int mine = ++turn;
        String words = box.getText().toString().trim();
        long session = handle.getAsLong();
        if (rows.getChildCount() == 0) say("Loading…");
        try {
            asking.execute(() -> {
                String[] lines = null;
                try { lines = NativeStories.songsNative(session, words); }
                catch (RuntimeException | LinkageError failed) { /* Said below. */ }
                String[] got = lines;
                activity.runOnUiThread(() -> {
                    if (closed || mine != turn) return;
                    List<Song> found = read(got);
                    if (got == null) say("Couldn’t load music");
                    else if (found.isEmpty()) say(words.isEmpty() ? "No results found" : "No results for “" + words + "”");
                    else list(found);
                    if (!found.isEmpty()) point(session, words, found);
                });
            });
        } catch (RejectedExecutionException gone) { /* It was closed. */ }
    }

    /** After the list, which does not wait for it. */
    private void point(long session, String words, List<Song> songs) {
        try {
            asking.execute(() -> {
                String[] lines = null;
                try { lines = NativeStories.highlightsNative(session, words); }
                catch (RuntimeException | LinkageError failed) { /* They go without. */ }
                Map<String, int[]> points = points(lines);
                activity.runOnUiThread(() -> {
                    if (closed) return;
                    for (Song song : songs) song.points = SongTimeline.fitting(points.getOrDefault(song.id, song.points), song.latest());
                    pointed.run();
                });
            });
        } catch (RejectedExecutionException gone) { /* It was closed. */ }
    }

    private void say(String words) {
        rows.removeAllViews();
        TextView line = ScreenParts.text(activity, words, 16, palette.muted);
        ScreenParts.inCenter(line);
        line.setPadding(dp(16), dp(32), dp(16), dp(32));
        rows.addView(line, new LinearLayout.LayoutParams(-1, -2));
    }

    private void list(List<Song> songs) {
        rows.removeAllViews();
        ((ScrollView) rows.getParent()).scrollTo(0, 0);
        String under = "";
        for (Song song : songs) {
            if (!song.section.equals(under)) {
                under = song.section;
                TextView heading = ScreenParts.text(activity, under, 14, palette.muted);
                heading.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
                ScreenParts.heading(heading);
                heading.setPadding(dp(16), dp(16), dp(16), dp(8));
                rows.addView(heading, new LinearLayout.LayoutParams(-1, -2));
            }
            rows.addView(row(song), new LinearLayout.LayoutParams(-1, -2));
        }
    }

    private View row(Song song) {
        LinearLayout row = new LinearLayout(activity) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        ScreenParts.touchable(row);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(dp(16), dp(8), dp(16), dp(8));
        row.setMinimumHeight(dp(64));
        row.setFocusable(true);
        row.addView(cover(song, 48), new LinearLayout.LayoutParams(dp(48), dp(48)));
        LinearLayout names = new LinearLayout(activity);
        names.setOrientation(LinearLayout.VERTICAL);
        names.setPadding(dp(12), 0, 0, 0);
        names.addView(line(song.title, 16, palette.ink));
        String below = song.artist.isEmpty() ? clock(song.lasts) : song.artist + " · " + clock(song.lasts);
        names.addView(line(below, 14, palette.muted));
        row.addView(names, new LinearLayout.LayoutParams(0, -2, 1));
        row.setContentDescription(song.title + ", " + below);
        row.setOnClickListener(v -> open(song));
        return row;
    }

    private TextView line(String words, int size, int color) {
        TextView line = ScreenParts.text(activity, words, size, color);
        line.setSingleLine(true);
        line.setEllipsize(TextUtils.TruncateAt.END);
        return line;
    }

    private ImageView cover(Song song, int size) {
        ImageView cover = new ImageView(activity);
        GradientDrawable ground = new GradientDrawable();
        ground.setCornerRadius(dp(8));
        ground.setColor(palette.surface);
        cover.setBackground(ground);
        cover.setClipToOutline(true);
        cover.setScaleType(ImageView.ScaleType.CENTER_CROP);
        cover.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        long session = handle.getAsLong();
        fetch(() -> {
            byte[] bytes = NativeStories.coverNative(session, song.id);
            Bitmap picture = bytes == null ? null : WebChatTools.sample(bytes, dp(size));
            if (picture != null) activity.runOnUiThread(() -> { if (!closed) cover.setImageBitmap(picture); });
        });
        return cover;
    }

    private void fetch(Runnable work) {
        try {
            workers.execute(() -> {
                try { work.run(); }
                catch (RuntimeException | LinkageError | OutOfMemoryError failed) { /* It goes without. */ }
            });
        } catch (RejectedExecutionException gone) { /* It was closed. */ }
    }

    private void open(Song song) {
        keyboardAway();
        LinearLayout view = new LinearLayout(activity);
        view.setOrientation(LinearLayout.VERTICAL);
        view.setGravity(Gravity.CENTER_HORIZONTAL);
        view.setPadding(dp(16), dp(8), dp(16), dp(16));
        TextView back = ScreenParts.backButton(activity, this::back);
        back.setTextColor(palette.link);
        LinearLayout.LayoutParams start = new LinearLayout.LayoutParams(dp(48), dp(48));
        start.gravity = Gravity.START;
        view.addView(back, start);
        ChatHeaderIcon.apply(back, ChatHeaderIcon.Icon.BACK, dp(48));
        view.addView(cover(song, 208), new LinearLayout.LayoutParams(dp(208), dp(208)));
        TextView title = line(song.title, 22, palette.ink);
        ScreenParts.inCenter(title);
        title.setPadding(0, dp(16), 0, 0);
        view.addView(title, new LinearLayout.LayoutParams(-1, -2));
        TextView artist = line(song.artist, 16, palette.muted);
        ScreenParts.inCenter(artist);
        view.addView(artist, new LinearLayout.LayoutParams(-1, -2));
        SongMark mark = new SongMark(activity, palette, 22);
        ScreenParts.touchable(mark);
        mark.setFocusable(true);
        mark.setOnClickListener(v -> { if (playing != null) playing.toggle(); });
        LinearLayout.LayoutParams middle = new LinearLayout.LayoutParams(dp(56), dp(56));
        middle.topMargin = dp(8);
        view.addView(mark, middle);
        TextView place = ScreenParts.text(activity, "", 14, palette.muted);
        ScreenParts.inCenter(place);
        view.addView(place, new LinearLayout.LayoutParams(-1, -2));
        Runnable told = () -> place.setText(clock(song.from) + " – " + clock(Math.min(song.lasts, song.from + NoteSong.PART_MS)));
        boolean[] picked = {false};
        SongTimeline bar = new SongTimeline(activity, palette, song.lasts, song.from, (ms, settled) -> {
            picked[0] = true;
            song.from = ms;
            told.run();
            if (settled && playing != null) playing.move(ms);
        });
        LinearLayout.LayoutParams across = new LinearLayout.LayoutParams(-1, dp(88));
        across.topMargin = dp(8);
        view.addView(bar, across);
        TextView done = ScreenParts.text(activity, "Done", 16, 0xffffffff);
        ScreenParts.inCenter(done);
        GradientDrawable pill = new GradientDrawable();
        pill.setCornerRadius(dp(24));
        pill.setColor(palette.outgoing);
        done.setBackground(pill);
        done.setFocusable(true);
        done.setOnClickListener(v -> {
            dismiss();
            chosen.accept(song);
        });
        LinearLayout.LayoutParams under = new LinearLayout.LayoutParams(-1, dp(48));
        under.topMargin = dp(16);
        view.addView(done, under);
        ScrollView whole = new ScrollView(activity);
        whole.addView(view);
        part = whole;
        browse.setVisibility(View.GONE);
        page.addView(whole, new LinearLayout.LayoutParams(-1, -1));
        long session = handle.getAsLong();
        boolean[] heard = {false};
        pointed = () -> {
            bar.points(song.points);
            // Starts at its best part, unless a person chose or it is already heard.
            if (song.points.length > 0 && !picked[0] && !heard[0]) {
                song.from = song.points[0];
                bar.from(song.from);
                if (playing != null) playing.move(song.from);
            }
            told.run();
            if (heard[0]) near(song);
        };
        pointed.run();
        playing = new NoteSong(activity, index -> NativeStories.pieceNative(session, song.id, true, index), song.from, new NoteSong.Told() {
            @Override public void state(int state) {
                mark.show(state);
                mark.setContentDescription(SongMark.says(state));
                if (state != NoteSong.PLAYING || heard[0]) return;
                heard[0] = true;
                near(song);
            }
            @Override public void at(int ms) { bar.playhead(ms); }
            @Override public void failed() {
                playing = null;
                mark.setVisibility(View.INVISIBLE);
                note.accept("Couldn’t play the song");
            }
        });
        if (NoteSong.muted(activity)) note.accept("Media volume is off");
    }

    /** The other best parts, so that a tap on one is heard at once. */
    private void near(Song song) {
        if (playing != null) for (int point : song.points) playing.ahead(point, song.lasts);
    }

    private void back() {
        pointed = () -> {};
        quiet();
        page.removeView(part);
        part = null;
        browse.setVisibility(View.VISIBLE);
    }

    private void quiet() {
        if (playing != null) playing.close();
        playing = null;
    }
}
