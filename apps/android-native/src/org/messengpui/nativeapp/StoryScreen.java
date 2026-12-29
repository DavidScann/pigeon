package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextUtils;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.VelocityTracker;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.Window;
import android.view.WindowManager;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;
import java.util.List;
import java.util.concurrent.Executor;

/**
 * One person's stories after another, over the whole window. A tap on the right goes on and on the left
 * goes back, holding stays, a drag down closes it, and a photo moves on by itself. A story counts as opened once it is on screen.
 * It can be answered in the chat with its owner, or deleted when it is the account's own; writing holds it too.
 */
final class StoryScreen {
    private static final long STAY_MS = 6_000, HOLD_MS = 250;
    private static final int EDGE = 1_920;
    private static final long SETTLE_MS = 180;

    interface Host {
        long handle();
        void face(TextView view, String person);
        /** Opens the chat with this person. */
        void message(Stories.Person person);
        /** Whether "Allow sending" is on. */
        boolean sending();
        void note(String text);
        /** One of the own ones was deleted, or may have been. */
        void removed();
    }

    private final Activity activity;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Executor worker;
    private final List<Stories.Person> people;
    private final Host host;
    private final Dialog dialog;
    private final ColorDrawable black = new ColorDrawable(Color.BLACK);
    /** Everything on show, which follows a drag down. */
    private final FrameLayout page;
    private final FrameLayout stage;
    private final LinearLayout bars;
    private final TextView face, name, when, message, delete, send;
    private final LinearLayout answer, reactions;
    private final EditText box;
    /** The picture on show, for an answer to it. */
    private byte[] onShow;
    private int person, card;
    /** One for each card shown: an answer for an earlier one is dropped. */
    private volatile int turn;
    private ChatPlayer player;
    private long left, since;
    private VelocityTracker speed;
    private float downX, downY;
    /** This touch drags the page, or did and has ended. */
    private boolean dragging, spent;
    private boolean ready, held, closed, writing, asking;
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
        window.setBackgroundDrawable(new ColorDrawable(Color.TRANSPARENT));
        FrameLayout root = new FrameLayout(activity);
        root.setFitsSystemWindows(true);
        root.setBackground(black);
        page = new FrameLayout(activity);
        root.addView(page, new FrameLayout.LayoutParams(-1, -1));
        stage = new FrameLayout(activity);
        page.addView(stage, new FrameLayout.LayoutParams(-1, -1));
        View touch = new View(activity);
        touch.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        touch.setOnTouchListener(this::touched);
        page.addView(touch, new FrameLayout.LayoutParams(-1, -1));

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
        page.addView(top, new FrameLayout.LayoutParams(-1, -2, Gravity.TOP));

        delete = pill("Delete");
        delete.setOnClickListener(v -> confirm());
        page.addView(delete, low());
        answer = new LinearLayout(activity);
        answer.setOrientation(LinearLayout.VERTICAL);
        answer.setPadding(dp(16), dp(24), dp(16), dp(16));
        answer.setBackground(new GradientDrawable(GradientDrawable.Orientation.BOTTOM_TOP, new int[] {0x99000000, 0}));
        reactions = new LinearLayout(activity);
        for (String emoji : Stories.REACTIONS) {
            TextView one = ScreenParts.text(activity, emoji, 28, Color.WHITE);
            ScreenParts.inCenter(one);
            one.setFocusable(true);
            one.setContentDescription("React with " + emoji);
            one.setOnClickListener(v -> react(one, emoji));
            reactions.addView(one, new LinearLayout.LayoutParams(0, dp(48), 1));
        }
        answer.addView(reactions, new LinearLayout.LayoutParams(-1, -2));
        LinearLayout line = new LinearLayout(activity);
        line.setGravity(Gravity.BOTTOM);
        box = new EditText(activity);
        box.setHint("Send message");
        box.setTextSize(16);
        box.setTextColor(Color.WHITE);
        box.setHintTextColor(0xffd0d2d6);
        box.setMaxLines(4);
        box.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
                | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT);
        box.setFilters(new InputFilter[] {new InputFilter.LengthFilter(2_000)});
        box.setSaveEnabled(false);
        box.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        box.setBackground(capsule());
        box.setMinHeight(dp(48));
        box.setPadding(dp(16), dp(12), dp(16), dp(12));
        box.setOnFocusChangeListener((v, focused) -> {
            writing = focused;
            rest();
        });
        line.addView(box, new LinearLayout.LayoutParams(0, -2, 1));
        send = ScreenParts.text(activity, "➤", 22, Color.WHITE);
        ScreenParts.inCenter(send);
        send.setContentDescription("Send");
        send.setFocusable(true);
        send.setVisibility(View.GONE);
        send.setOnClickListener(v -> answer());
        line.addView(send, new LinearLayout.LayoutParams(dp(48), dp(48)));
        box.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void onTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void afterTextChanged(Editable s) {
                send.setVisibility(s.toString().trim().isEmpty() ? View.GONE : View.VISIBLE);
                // What is written waits until it is sent, or left by a tap.
                rest();
            }
        });
        LinearLayout.LayoutParams under = new LinearLayout.LayoutParams(-1, -2);
        under.topMargin = dp(8);
        answer.addView(line, under);
        page.addView(answer, new FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM));

        message = pill("Send message");
        message.setOnClickListener(v -> {
            Stories.Person to = this.people.get(person);
            dialog.dismiss();
            host.message(to);
        });
        page.addView(message, low());

        dialog.setContentView(root);
        dialog.setOnDismissListener(d -> {
            closed = true;
            page.animate().cancel();
            recycle();
            main.removeCallbacks(next);
            main.removeCallbacks(tick);
            clear();
            done.run();
        });
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE
                | WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN);
        // Something else than the box has the focus until it is tapped.
        root.setFocusableInTouchMode(true);
        dialog.show();
        window.setLayout(-1, -1);
        root.requestFocus();
        card = people.get(person).start();
        load();
        main.post(tick);
    }

    void dismiss() { dialog.dismiss(); }

    private int dp(int n) { return ScreenParts.dp(activity, n); }

    private GradientDrawable capsule() {
        GradientDrawable pill = new GradientDrawable();
        pill.setCornerRadius(dp(24));
        pill.setColor(0x66000000);
        pill.setStroke(dp(1), 0x99ffffff);
        return pill;
    }

    private TextView pill(String label) {
        TextView view = ScreenParts.text(activity, label, 16, Color.WHITE);
        view.setGravity(Gravity.CENTER);
        view.setPadding(dp(24), 0, dp(24), 0);
        view.setFocusable(true);
        view.setBackground(capsule());
        return view;
    }

    private FrameLayout.LayoutParams low() {
        FrameLayout.LayoutParams low = new FrameLayout.LayoutParams(-2, dp(48), Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        low.bottomMargin = dp(16);
        return low;
    }

    /** What can be done with the card on show. */
    private void foot(Stories.Person who, Stories.Card what) {
        boolean sending = host.sending(), answers = !who.own && sending && what.answer && who.thread != null;
        delete.setVisibility(who.own && sending ? View.VISIBLE : View.GONE);
        answer.setVisibility(answers ? View.VISIBLE : View.GONE);
        message.setVisibility(who.own || answers ? View.GONE : View.VISIBLE);
    }

    private void stopWriting() {
        InputMethodManager keyboard = (InputMethodManager) activity.getSystemService(Context.INPUT_METHOD_SERVICE);
        if (keyboard != null) keyboard.hideSoftInputFromWindow(box.getWindowToken(), 0);
        box.clearFocus();
    }

    private void react(TextView tapped, String emoji) {
        Stories.Card what = people.get(person).stories().get(card);
        tapped.animate().scaleX(1.6f).scaleY(1.6f).setDuration(120)
                .withEndAction(() -> tapped.animate().scaleX(1).scaleY(1).setDuration(160));
        long handle = host.handle();
        worker.execute(() -> {
            int done = StoryCompose.made(() -> NativeStories.reactNative(handle, what.id, emoji));
            if (done != NativeStories.DONE) main.post(() -> host.note(done == NativeStories.NOT_DONE ? "Couldn’t send your reaction"
                    : "Couldn’t confirm that your reaction was sent"));
        });
    }

    /** Sends what is written, once. It is given back only when it certainly did not go. */
    private void answer() {
        String text = box.getText().toString().trim();
        if (text.isEmpty()) return;
        Stories.Person who = people.get(person);
        Stories.Card what = who.stories().get(card);
        byte[] picture = onShow;
        int mine = turn;
        long handle = host.handle();
        box.setText("");
        stopWriting();
        worker.execute(() -> {
            int done = StoryCompose.made(() -> {
                StoryPhoto small = null;
                try { small = StoryPhoto.small(what.video() ? NativeStories.fileNative(handle, what.id, true) : picture); }
                catch (RuntimeException | OutOfMemoryError unreadable) { /* It goes without. */ }
                return NativeStories.replyNative(handle, what.id, who.thread, text, small == null ? null : small.jpeg,
                        small == null ? 0 : small.shown.getWidth(), small == null ? 0 : small.shown.getHeight());
            });
            main.post(() -> {
                host.note(done == NativeStories.DONE ? "Reply sent" : done == NativeStories.NOT_DONE ? "Couldn’t send your reply"
                        : "Couldn’t confirm that your reply was sent");
                if (done == NativeStories.NOT_DONE && !closed && mine == turn && box.length() == 0) box.setText(text);
            });
        });
    }

    private void confirm() {
        Stories.Card what = people.get(person).stories().get(card);
        asking = true;
        rest();
        AlertDialog question = new ChatQuestion(activity)
                .setTitle(what.video() ? "Delete video?" : "Delete photo?")
                .setMessage(what.video() ? "Delete this video from your story?" : "Delete this photo from your story?")
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Delete", (d, i) -> remove(what)).create();
        question.setOnDismissListener(d -> {
            asking = false;
            if (!closed) rest();
        });
        question.show();
    }

    private void remove(Stories.Card what) {
        long handle = host.handle();
        dialog.dismiss();
        worker.execute(() -> {
            int done = StoryCompose.made(() -> NativeStories.deleteNative(handle, what.id));
            main.post(() -> {
                host.note(done == NativeStories.DONE ? "Deleted from your story"
                        : done == NativeStories.NOT_DONE ? "Couldn’t delete it" : "Couldn’t confirm that it was deleted");
                if (done != NativeStories.NOT_DONE) host.removed();
            });
        });
    }

    private boolean touched(View view, MotionEvent event) {
        if (writing) {
            if (event.getActionMasked() == MotionEvent.ACTION_UP) stopWriting();
            return true;
        }
        // The view moves along with the page, so its own coordinates say nothing.
        float x = event.getRawX() - downX, y = event.getRawY() - downY;
        if (speed != null) {
            MotionEvent still = MotionEvent.obtain(event);
            still.offsetLocation(event.getRawX() - event.getX(), event.getRawY() - event.getY());
            speed.addMovement(still);
            still.recycle();
        }
        switch (event.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
                page.animate().cancel();
                place(0);
                recycle();
                speed = VelocityTracker.obtain();
                downX = event.getRawX();
                downY = event.getRawY();
                dragging = spent = false;
                held = true;
                rest();
                return true;
            case MotionEvent.ACTION_MOVE:
                if (!dragging && !spent)
                    dragging = ViewerMath.axis(x, y, ViewConfiguration.get(activity).getScaledTouchSlop()) == ViewerMath.DOWN;
                if (dragging) place(Math.max(0, y));
                return true;
            case MotionEvent.ACTION_POINTER_DOWN:
                if (dragging) back();
                spent = true;
                return true;
            case MotionEvent.ACTION_UP:
                if (dragging) {
                    speed.computeCurrentVelocity(1_000);
                    boolean leaves = ViewerMath.dismisses(y, speed.getYVelocity(), page.getHeight(),
                            ViewConfiguration.get(activity).getScaledTouchSlop(), dp(400));
                    recycle();
                    // It stays held while it leaves, so that no other story comes.
                    if (leaves) settle(page.getHeight(), dialog::dismiss);
                    else back();
                    return true;
                }
                recycle();
                held = false;
                rest();
                if (!spent && event.getEventTime() - event.getDownTime() < HOLD_MS) {
                    boolean back = event.getX() < view.getWidth() / 3f;
                    if (view.getLayoutDirection() == View.LAYOUT_DIRECTION_RTL) back = event.getX() > view.getWidth() * 2 / 3f;
                    move(back ? -1 : 1);
                }
                return true;
            case MotionEvent.ACTION_CANCEL:
                recycle();
                back();
                return true;
            default: return true;
        }
    }

    private void recycle() {
        if (speed != null) speed.recycle();
        speed = null;
    }

    private void place(float y) {
        page.setTranslationY(y);
        black.setAlpha(Math.round(255 * ViewerMath.backdrop(y, page.getHeight())));
    }

    /** The page returns to its place and the story goes on. */
    private void back() {
        dragging = held = false;
        rest();
        settle(0, () -> {});
    }

    private void settle(float y, Runnable end) {
        page.animate().translationY(y).setDuration(SETTLE_MS)
                .setUpdateListener(a -> black.setAlpha(Math.round(255 * ViewerMath.backdrop(page.getTranslationY(), page.getHeight()))))
                .withEndAction(() -> { if (!closed) end.run(); });
    }

    private void move(int by) {
        if (closed) return;
        card += by;
        if (card < 0) {
            if (person == 0) card = 0;
            else card = people.get(--person).stories().size() - 1;
        } else if (card >= people.get(person).stories().size()) {
            if (person + 1 == people.size()) { dialog.dismiss(); return; }
            card = people.get(++person).start();
        }
        load();
    }

    private void clear() {
        if (player != null) player.release();
        player = null;
        stage.removeAllViews();
        onShow = null;
    }

    private void load() {
        clear();
        if (writing) stopWriting();
        box.setText("");
        main.removeCallbacks(next);
        ready = false;
        left = STAY_MS;
        int mine = ++turn;
        Stories.Person who = people.get(person);
        Stories.Card what = who.stories().get(card);
        GradientDrawable ground = new GradientDrawable();
        ground.setCornerRadius(dp(20));
        ground.setColor(NativeInboxAdapter.avatarColor(who.id));
        face.setBackground(ground);
        face.setText(NativeInboxAdapter.initial(who.name));
        host.face(face, who.face());
        name.setText(who.name);
        foot(who, what);
        when.setText(Stories.ago(what.at, System.currentTimeMillis() / 1000));
        bars.removeAllViews();
        for (int i = 0; i < who.stories().size(); i++) {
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
        ProgressBar wait = new ProgressBar(activity);
        wait.setContentDescription("Loading…");
        stage.addView(wait, new FrameLayout.LayoutParams(dp(48), dp(48), Gravity.CENTER));
        long handle = host.handle();
        worker.execute(() -> {
            if (mine != turn) return;
            byte[] bytes = null;
            MediaPieces pieces = null;
            try {
                if (what.video()) pieces = MediaPieces.video(index -> NativeStories.pieceNative(handle, what.id, false, index));
                if (pieces == null) bytes = NativeStories.fileNative(handle, what.id, false);
            } catch (RuntimeException | LinkageError failed) { /* Said below. */ }
            MediaPieces coming = pieces;
            Drawable picture = bytes == null || what.video() ? null : GifShelf.drawable(activity, bytes, EDGE, true);
            byte[] file = bytes;
            main.post(() -> {
                if (closed || mine != turn) {
                    if (coming != null) coming.close();
                    return;
                }
                stage.removeAllViews();
                onShow = file;
                if (coming != null) video(what, new ChatPlayer(activity, coming, false));
                else if (what.video() && file != null) video(what, new ChatPlayer(activity, file, true, false));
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

    private void video(Stories.Card what, ChatPlayer own) {
        player = own;
        own.onEnd(() -> { if (own == player) main.post(next); });
        if (stays()) own.pause();
        stage.addView(own, new FrameLayout.LayoutParams(-1, -1));
        ProgressBar wait = new ProgressBar(activity);
        wait.setContentDescription("Loading…");
        stage.addView(wait, new FrameLayout.LayoutParams(dp(48), dp(48), Gravity.CENTER));
        own.onFirstFrame(() -> {
            if (own != player) return;
            wait.setVisibility(View.GONE);
            if (!ready) shown(what);
        });
        own.onWait(waits -> wait.setVisibility(waits ? View.VISIBLE : View.GONE));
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

    private boolean stays() { return held || writing || asking || box.length() > 0; }

    /** Runs the time of a photo, or stops it while held. */
    private void rest() {
        if (player != null) {
            if (stays()) player.pause();
            else player.carryOn();
            return;
        }
        main.removeCallbacks(next);
        long now = SystemClock.uptimeMillis();
        if (!ready) return;
        if (stays()) {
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
