package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.Window;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;
import java.util.List;
import java.util.concurrent.Executor;

/**
 * One person's note and stories after another, over the whole window. A tap on the right goes on and on the left
 * goes back, holding stays, and a photo or a note moves on by itself. A story counts as opened once it is on screen.
 */
final class StoryScreen {
    private static final long STAY_MS = 6_000, HOLD_MS = 250;
    private static final int EDGE = 1_920;

    interface Host {
        long handle();
        void face(TextView view, String person);
        /** Opens the chat with this person. */
        void message(Stories.Person person);
    }

    private final Activity activity;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Executor worker;
    private final List<Stories.Person> people;
    private final Host host;
    private final Dialog dialog;
    private final FrameLayout stage;
    private final LinearLayout bars;
    private final TextView face, name, when;
    private int person, card;
    /** One for each card shown: an answer for an earlier one is dropped. */
    private volatile int turn;
    private ChatPlayer player;
    private long left, since;
    private boolean ready, held, closed;
    private final Runnable next = () -> move(1);
    private final Runnable tick = new Runnable() {
        @Override public void run() {
            progress();
            if (!closed) main.postDelayed(this, 50);
        }
    };

    static StoryScreen show(Activity activity, List<Stories.Person> people, Stories.Person first, Executor worker,
            Host host, Runnable closed) {
        return new StoryScreen(activity, people, first, worker, host, closed);
    }

    private StoryScreen(Activity activity, List<Stories.Person> people, Stories.Person first, Executor worker,
            Host host, Runnable done) {
        this.activity = activity;
        this.people = people;
        this.worker = worker;
        this.host = host;
        person = Math.max(0, people.indexOf(first));
        dialog = new Dialog(activity, android.R.style.Theme_Material_NoActionBar);
        Window window = dialog.getWindow();
        LockGate.guard(window);
        window.setBackgroundDrawable(new ColorDrawable(Color.BLACK));
        FrameLayout root = new FrameLayout(activity);
        root.setFitsSystemWindows(true);
        stage = new FrameLayout(activity);
        root.addView(stage, new FrameLayout.LayoutParams(-1, -1));
        View touch = new View(activity);
        touch.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        touch.setOnTouchListener(this::touched);
        root.addView(touch, new FrameLayout.LayoutParams(-1, -1));

        LinearLayout top = new LinearLayout(activity);
        top.setOrientation(LinearLayout.VERTICAL);
        top.setPadding(dp(8), dp(8), dp(8), 0);
        GradientDrawable shade = new GradientDrawable(GradientDrawable.Orientation.TOP_BOTTOM, new int[] {0x99000000, 0});
        top.setBackground(shade);
        bars = new LinearLayout(activity);
        top.addView(bars, new LinearLayout.LayoutParams(-1, dp(3)));
        LinearLayout who = new LinearLayout(activity);
        who.setGravity(Gravity.CENTER_VERTICAL);
        face = ScreenParts.text(activity, "", 16, Color.WHITE);
        face.setGravity(Gravity.CENTER);
        face.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        LinearLayout.LayoutParams small = new LinearLayout.LayoutParams(dp(40), dp(40));
        small.setMarginStart(dp(8));
        who.addView(face, small);
        name = ScreenParts.text(activity, "", 16, Color.WHITE);
        name.setSingleLine(true);
        name.setEllipsize(TextUtils.TruncateAt.END);
        name.setPadding(dp(12), 0, dp(8), 0);
        who.addView(name, new LinearLayout.LayoutParams(-2, -2));
        when = ScreenParts.text(activity, "", 14, 0xffd0d2d6);
        who.addView(when, new LinearLayout.LayoutParams(0, -2, 1));
        TextView close = ScreenParts.text(activity, "✕", 22, Color.WHITE);
        close.setGravity(Gravity.CENTER);
        close.setContentDescription("Close");
        close.setFocusable(true);
        close.setOnClickListener(v -> dialog.dismiss());
        who.addView(close, new LinearLayout.LayoutParams(dp(48), dp(48)));
        top.addView(who, new LinearLayout.LayoutParams(-1, dp(56)));
        root.addView(top, new FrameLayout.LayoutParams(-1, -2, Gravity.TOP));

        TextView message = ScreenParts.text(activity, "Send message", 16, Color.WHITE);
        message.setGravity(Gravity.CENTER);
        message.setPadding(dp(24), 0, dp(24), 0);
        message.setFocusable(true);
        GradientDrawable pill = new GradientDrawable();
        pill.setCornerRadius(dp(24));
        pill.setColor(0x66000000);
        pill.setStroke(dp(1), 0x99ffffff);
        message.setBackground(pill);
        message.setOnClickListener(v -> {
            Stories.Person to = this.people.get(person);
            dialog.dismiss();
            host.message(to);
        });
        FrameLayout.LayoutParams low = new FrameLayout.LayoutParams(-2, dp(48), Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        low.bottomMargin = dp(16);
        root.addView(message, low);

        dialog.setContentView(root);
        dialog.setOnDismissListener(d -> {
            closed = true;
            main.removeCallbacks(next);
            main.removeCallbacks(tick);
            clear();
            done.run();
        });
        dialog.show();
        window.setLayout(-1, -1);
        card = people.get(person).start();
        load();
        main.post(tick);
    }

    void dismiss() { dialog.dismiss(); }

    private int dp(int n) { return ScreenParts.dp(activity, n); }

    private boolean touched(View view, MotionEvent event) {
        switch (event.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
                held = true;
                rest();
                return true;
            case MotionEvent.ACTION_UP:
                held = false;
                rest();
                if (event.getEventTime() - event.getDownTime() < HOLD_MS) {
                    boolean back = event.getX() < view.getWidth() / 3f;
                    if (view.getLayoutDirection() == View.LAYOUT_DIRECTION_RTL) back = event.getX() > view.getWidth() * 2 / 3f;
                    move(back ? -1 : 1);
                }
                return true;
            case MotionEvent.ACTION_CANCEL:
                held = false;
                rest();
                return true;
            default: return true;
        }
    }

    private void move(int by) {
        if (closed) return;
        card += by;
        if (card < 0) {
            if (person == 0) card = 0;
            else card = people.get(--person).cards.size() - 1;
        } else if (card >= people.get(person).cards.size()) {
            if (person + 1 == people.size()) { dialog.dismiss(); return; }
            card = people.get(++person).start();
        }
        load();
    }

    private void clear() {
        if (player != null) player.release();
        player = null;
        stage.removeAllViews();
    }

    private void load() {
        clear();
        main.removeCallbacks(next);
        ready = false;
        left = STAY_MS;
        int mine = ++turn;
        Stories.Person who = people.get(person);
        Stories.Card what = who.cards.get(card);
        GradientDrawable ground = new GradientDrawable();
        ground.setCornerRadius(dp(20));
        ground.setColor(NativeInboxAdapter.avatarColor(who.id));
        face.setBackground(ground);
        face.setText(NativeInboxAdapter.initial(who.name));
        host.face(face, who.face());
        name.setText(who.name);
        when.setText(Stories.ago(what.at, System.currentTimeMillis() / 1000));
        bars.removeAllViews();
        for (int i = 0; i < who.cards.size(); i++) {
            ProgressBar bar = new ProgressBar(activity, null, android.R.attr.progressBarStyleHorizontal);
            bar.setMax(1_000);
            bar.setProgress(i < card ? 1_000 : 0);
            bar.setProgressTintList(ColorStateList.valueOf(Color.WHITE));
            bar.setProgressBackgroundTintList(ColorStateList.valueOf(Color.WHITE));
            bar.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(0, -1, 1);
            place.setMargins(dp(2), 0, dp(2), 0);
            bars.addView(bar, place);
        }
        if (what.note()) {
            note(what);
            shown(what);
            return;
        }
        ProgressBar wait = new ProgressBar(activity);
        wait.setContentDescription("Loading…");
        stage.addView(wait, new FrameLayout.LayoutParams(dp(48), dp(48), Gravity.CENTER));
        long handle = host.handle();
        worker.execute(() -> {
            if (mine != turn) return;
            byte[] bytes = null;
            try { bytes = NativeStories.fileNative(handle, what.id, false); }
            catch (RuntimeException | LinkageError failed) { /* Said below. */ }
            Drawable picture = bytes == null || what.video() ? null : GifShelf.drawable(activity, bytes, EDGE, true);
            byte[] file = bytes;
            main.post(() -> {
                if (closed || mine != turn) return;
                stage.removeAllViews();
                if (what.video() && file != null) video(what, file);
                else if (picture != null) {
                    ImageView image = new ImageView(activity);
                    image.setScaleType(ImageView.ScaleType.FIT_CENTER);
                    image.setImageDrawable(picture);
                    image.setContentDescription("Photo from " + people.get(person).name);
                    stage.addView(image, new FrameLayout.LayoutParams(-1, -1));
                    shown(what);
                } else {
                    TextView failed = ScreenParts.text(activity, "Couldn’t load story", 16, Color.WHITE);
                    stage.addView(failed, new FrameLayout.LayoutParams(-2, -2, Gravity.CENTER));
                }
            });
        });
    }

    private void note(Stories.Card what) {
        LinearLayout words = new LinearLayout(activity);
        words.setOrientation(LinearLayout.VERTICAL);
        words.setGravity(Gravity.CENTER);
        words.setPadding(dp(32), 0, dp(32), 0);
        if (!what.text.isEmpty()) {
            TextView text = ScreenParts.text(activity, what.text, 28, Color.WHITE);
            ScreenParts.inCenter(text);
            words.addView(text, new LinearLayout.LayoutParams(-1, -2));
        }
        if (!what.title.isEmpty()) {
            TextView song = ScreenParts.text(activity, "♪ " + what.song(), what.text.isEmpty() ? 22 : 16, Color.WHITE);
            ScreenParts.inCenter(song);
            song.setPadding(0, dp(12), 0, 0);
            words.addView(song, new LinearLayout.LayoutParams(-1, -2));
        }
        GradientDrawable ground = new GradientDrawable(GradientDrawable.Orientation.TOP_BOTTOM, new int[] {0xff2b2d34, 0xff14151a});
        words.setBackground(ground);
        stage.addView(words, new FrameLayout.LayoutParams(-1, -1));
    }

    private void video(Stories.Card what, byte[] file) {
        ChatPlayer own = player = new ChatPlayer(activity, file, true, false);
        own.onFirstFrame(() -> { if (own == player && !ready) shown(what); });
        own.onEnd(() -> { if (own == player) main.post(next); });
        if (held) own.pause();
        stage.addView(own, new FrameLayout.LayoutParams(-1, -1));
    }

    /** It is on screen: it counts as opened, and its time runs. */
    private void shown(Stories.Card what) {
        ready = true;
        since = SystemClock.uptimeMillis();
        rest();
        if (what.seen) return;
        what.seen = true;
        long handle = host.handle();
        worker.execute(() -> {
            try { NativeStories.seenNative(handle, what.id); }
            catch (RuntimeException | LinkageError failed) { /* Stays unseen for its owner. */ }
        });
    }

    /** Runs the time of a photo or note, or stops it while held. */
    private void rest() {
        if (player != null) {
            if (held) player.pause();
            else player.carryOn();
            return;
        }
        main.removeCallbacks(next);
        long now = SystemClock.uptimeMillis();
        if (!ready) return;
        if (held) {
            if (since > 0) left -= now - since;
            since = 0;
        } else {
            if (since == 0) since = now;
            main.postDelayed(next, Math.max(0, left - (now - since)));
        }
    }

    private void progress() {
        if (closed || !ready || card >= bars.getChildCount()) return;
        float part = player != null ? player.part()
                : 1f - (left - (since == 0 ? 0 : SystemClock.uptimeMillis() - since)) / (float) STAY_MS;
        ((ProgressBar) bars.getChildAt(card)).setProgress(Math.round(1_000 * Math.max(0, Math.min(1, part))));
    }
}
