package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.graphics.Bitmap;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.InsetDrawable;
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
import android.view.animation.PathInterpolator;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.FrameLayout;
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
    /** As the pages of a chat come and go. */
    private static final long IN_MS = 260, OUT_MS = 200;
    private final PathInterpolator pace = new PathInterpolator(0.4f, 0, 0.2f, 1);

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
    private final FrameLayout page;
    private final LinearLayout rows;
    private final View browse;
    private final EditText box;
    private View part;
    private NoteSong playing;
    private SongShape shape;
    /** The mark of the song in the list that plays, or null. */
    private SongMark sampled;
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
        page = new FrameLayout(activity);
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
        page.addView(list, new FrameLayout.LayoutParams(-1, -1));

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
        AttachSheet.rises(window);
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
        if (part == null) quiet();
        rows.removeAllViews();
        TextView line = ScreenParts.text(activity, words, 16, palette.muted);
        ScreenParts.inCenter(line);
        line.setPadding(dp(16), dp(32), dp(16), dp(32));
        rows.addView(line, new LinearLayout.LayoutParams(-1, -2));
    }

    private void list(List<Song> songs) {
        if (part == null) quiet();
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
        SongMark mark = new SongMark(activity, palette, 18);
        mark.show(NoteSong.PAUSED);
        mark.setFocusable(true);
        mark.setBackground(new InsetDrawable(disc(), dp(4)));
        mark.setContentDescription("Play " + song.title);
        mark.setOnClickListener(v -> sample(song, mark));
        LinearLayout.LayoutParams end = new LinearLayout.LayoutParams(dp(48), dp(48));
        end.setMarginStart(dp(8));
        row.addView(mark, end);
        row.setContentDescription(song.title + ", " + below);
        row.setOnClickListener(v -> open(song));
        return row;
    }

    /** Plays the best part of a song from the list, or stops it. */
    private void sample(Song song, SongMark mark) {
        boolean stops = sampled == mark;
        quiet();
        if (stops) return;
        sampled = mark;
        long session = handle.getAsLong();
        playing = new NoteSong(activity, index -> NativeStories.pieceNative(session, song.id, true, index),
                song.points.length > 0 ? song.points[0] : song.from, new NoteSong.Told() {
            @Override public void state(int state) {
                mark.show(state);
                mark.setContentDescription(SongMark.says(state) + " " + song.title);
                if (state == NoteSong.PLAYING && shape == null) shape = playing.shape(activity, () -> {}, false);
            }
            @Override public void at(int ms) { if (shape != null) mark.hear(shape.bands(ms)); }
            @Override public void failed() {
                playing = null;
                quiet();
                note.accept("Couldn’t play the song");
            }
        });
        if (NoteSong.muted(activity)) note.accept("Media volume is off");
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
        quiet();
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
        view.addView(cover(song, 176), new LinearLayout.LayoutParams(dp(176), dp(176)));
        TextView title = line(song.title, 22, palette.ink);
        ScreenParts.inCenter(title);
        title.setPadding(0, dp(16), 0, 0);
        view.addView(title, new LinearLayout.LayoutParams(-1, -2));
        TextView artist = line(song.artist, 16, palette.muted);
        ScreenParts.inCenter(artist);
        view.addView(artist, new LinearLayout.LayoutParams(-1, -2));
        SongMark mark = new SongMark(activity, palette, 20);
        mark.setBackground(disc());
        mark.setFocusable(true);
        mark.setOnClickListener(v -> { if (playing != null) playing.toggle(); });
        TextView place = ScreenParts.text(activity, "", 14, palette.muted);
        ScreenParts.inCenter(place);
        Runnable told = () -> place.setText(clock(song.from) + " – " + clock(Math.min(song.lasts, song.from + NoteSong.PART_MS)));
        boolean[] picked = {false};
        SongTimeline bar = new SongTimeline(activity, palette, song.lasts, song.from, (ms, settled) -> {
            picked[0] = true;
            song.from = ms;
            told.run();
            if (!settled) return;
            if (playing != null) playing.move(ms);
            if (shape != null) shape.near(ms);
        });
        LinearLayout controls = new LinearLayout(activity);
        controls.setGravity(Gravity.CENTER_VERTICAL);
        controls.addView(bar.line, new LinearLayout.LayoutParams(0, dp(48), 1));
        LinearLayout.LayoutParams beside = new LinearLayout.LayoutParams(dp(48), dp(48));
        beside.setMarginStart(dp(8));
        controls.addView(mark, beside);
        LinearLayout.LayoutParams across = new LinearLayout.LayoutParams(-1, -2);
        across.topMargin = dp(24);
        view.addView(controls, across);
        LinearLayout.LayoutParams close = new LinearLayout.LayoutParams(-1, dp(80));
        close.topMargin = dp(8);
        // From edge to edge, as the song goes on beyond them.
        close.setMarginStart(-dp(16));
        close.setMarginEnd(-dp(16));
        view.addView(bar.wave, close);
        LinearLayout.LayoutParams times = new LinearLayout.LayoutParams(-1, -2);
        times.topMargin = dp(8);
        view.addView(place, times);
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
        GradientDrawable sheet = new GradientDrawable();
        sheet.setColor(palette.background);
        float corner = dp(28);
        sheet.setCornerRadii(new float[] {corner, corner, corner, corner, 0, 0, 0, 0});
        whole.setBackground(sheet);
        view.setClipToPadding(false);
        view.setClipChildren(false);
        whole.addView(view);
        part = whole;
        float way = page.getWidth() * (page.getLayoutDirection() == View.LAYOUT_DIRECTION_RTL ? -1 : 1);
        browse.animate().translationX(-way / 4).alpha(0).setDuration(IN_MS).setInterpolator(pace)
                .withEndAction(() -> { if (part != null) browse.setVisibility(View.GONE); });
        whole.setTranslationX(way);
        whole.animate().translationX(0).setDuration(IN_MS).setInterpolator(pace);
        page.addView(whole, new FrameLayout.LayoutParams(-1, -1));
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
                // After the sound itself, which it would slow down.
                shape = playing.shape(activity, bar::draw, true);
                bar.shape(shape);
            }
            @Override public void at(int ms) {
                bar.playhead(ms);
                if (shape != null) mark.hear(shape.bands(ms));
            }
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
        View gone = part;
        part = null;
        float way = page.getWidth() * (page.getLayoutDirection() == View.LAYOUT_DIRECTION_RTL ? -1 : 1);
        gone.animate().translationX(way).setDuration(OUT_MS).setInterpolator(pace).withEndAction(() -> page.removeView(gone));
        browse.setVisibility(View.VISIBLE);
        browse.setTranslationX(-way / 4);
        browse.setAlpha(0);
        browse.animate().translationX(0).alpha(1).setDuration(OUT_MS).setInterpolator(pace);
    }

    private android.graphics.drawable.Drawable disc() {
        GradientDrawable disc = new GradientDrawable();
        disc.setShape(GradientDrawable.OVAL);
        disc.setColor(palette.surface);
        return new android.graphics.drawable.RippleDrawable(android.content.res.ColorStateList.valueOf(palette.divider), disc, null);
    }

    private void quiet() {
        if (sampled != null) sampled.show(NoteSong.PAUSED);
        sampled = null;
        if (shape != null) shape.close();
        shape = null;
        if (playing != null) playing.close();
        playing = null;
    }
}
