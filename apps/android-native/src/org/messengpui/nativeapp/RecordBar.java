package org.messengpui.nativeapp;

import android.animation.Animator;
import android.animation.AnimatorListenerAdapter;
import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.RectF;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.text.TextPaint;
import android.os.SystemClock;
import android.view.Gravity;
import android.view.HapticFeedbackConstants;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewAnimationUtils;
import android.view.ViewGroup;
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.LinearLayout;
import android.widget.TextView;

/**
 * What stands over the message box while a voice message is made: the sound as it comes, the time, and what can be
 * done with it. While the microphone is held only the finger acts, and a lock floats above it. Locked, or started
 * with a tap, it has buttons; once stopped it plays what was recorded. It records and plays nothing itself.
 */
final class RecordBar extends LinearLayout {
    interface Control {
        void discard();
        void stop();
        /** Plays what was recorded, or pauses it. */
        void play();
        void send();
    }

    private static final int HELD = 0, LOCKED = 1, REVIEW = 2;
    /** How it goes: it fades, flies off or falls into the bin. */
    static final int DONE = 0, SENT = 1, DELETED = 2;

    private final float density;
    private final Palette palette;
    private final TextView trash, key, time, send;
    private final LinearLayout pill;
    private final GradientDrawable ground = new GradientDrawable();
    private final Wave wave;
    private final Mark trashMark, keyMark;
    private final Lock lock;
    private final Halo halo;
    /** The composer's row, which comes and goes against this. */
    private final View under;
    private ValueAnimator widening;
    private Animator arriving;
    private int ending = DONE;
    private boolean going, leaving;
    private ViewGroup window;
    private int quiet, phase;

    RecordBar(Context context, Palette palette, float density, View under, Control control) {
        super(context);
        this.under = under;
        this.density = density;
        this.palette = palette;
        setGravity(Gravity.CENTER_VERTICAL);
        setPadding(dp(4), 0, dp(4), 0);
        // What lies under it must not be pressed through it.
        setClickable(true);
        setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        trash = button(context, "Delete recording");
        trashMark = new Mark(Mark.TRASH, dp(22));
        trash.setBackground(trashMark);
        trash.setOnClickListener(v -> {
            ending = DELETED;
            control.discard();
        });
        addView(trash, new LayoutParams(dp(48), dp(48)));
        pill = new LinearLayout(context);
        pill.setGravity(Gravity.CENTER_VERTICAL);
        ground.setCornerRadius(dp(24));
        pill.setBackground(ground);
        key = button(context, "Stop recording");
        keyMark = new Mark(Mark.STOP, dp(20));
        key.setBackground(keyMark);
        key.setOnClickListener(v -> { if (phase == REVIEW) control.play(); else control.stop(); });
        pill.addView(key, new LayoutParams(dp(48), dp(48)));
        wave = new Wave(context, density);
        pill.addView(wave, new LayoutParams(0, dp(48), 1));
        time = new TextView(context);
        time.setTextSize(14);
        time.setFontFeatureSettings("tnum");
        time.setPaddingRelative(dp(8), 0, dp(16), 0);
        pill.addView(time, new LayoutParams(-2, -2));
        addView(pill, new LayoutParams(0, dp(48), 1));
        send = button(context, "Send");
        send.setOnClickListener(v -> {
            ending = SENT;
            control.send();
        });
        addView(send, new LayoutParams(dp(48), dp(48)));
        lock = new Lock(palette, density);
        halo = new Halo(pill, density);
        setVisibility(GONE);
    }

    private static TextView button(Context context, String name) {
        TextView button = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        button.setFocusable(true);
        button.setContentDescription(name);
        return button;
    }

    private int dp(int n) { return Math.round(density * n); }

    /** {@code still} is that of the bin, which stands on the composer's own ground. */
    void color(int value, int still) {
        quiet = still;
        int ink = palette.inkOn(value);
        ground.setColor(value);
        keyMark.color = wave.color = ink;
        time.setTextColor(ink);
        send.setTextColor(value);
        ChatHeaderIcon.apply(send, ChatHeaderIcon.Icon.SEND, dp(48));
        trashMark.color = still;
        lock.color = halo.color = value;
        invalidate();
    }

    boolean showing() { return getVisibility() == VISIBLE && !going; }

    /** While it goes, what is under it can be used already. */
    @Override public boolean dispatchTouchEvent(MotionEvent event) { return !going && super.dispatchTouchEvent(event); }

    /** The microphone is held; {@code x} and {@code y} are where on the screen. */
    void held(float x, float y) {
        begin(HELD, x);
        widen(0, false);
        send.setVisibility(INVISIBLE);
        if (window == null && getRootView() instanceof ViewGroup) {
            window = (ViewGroup)getRootView();
            int[] at = new int[2];
            window.getLocationOnScreen(at);
            lock.place(window, x - at[0], y - at[1]);
            halo.place(x - at[0], y - at[1], getLayoutDirection() == LAYOUT_DIRECTION_RTL);
            window.getOverlay().add(halo);
            window.getOverlay().add(lock);
        }
    }

    /** It goes on without the finger, or was started with a tap at {@code x}. */
    void locked(float x) {
        boolean slidUp = showing() && phase == HELD;
        begin(LOCKED, x);
        unlock(slidUp);
        slid(0, 0, false);
        buttons(slidUp);
        mark(Mark.STOP, "Stop recording");
        // A screen reader was on the microphone, which is covered now.
        key.performAccessibilityAction(AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS, null);
    }

    /** Started with a tap on {@code from}, which it grows out of. */
    void locked(View from) {
        int[] at = new int[2];
        from.getLocationOnScreen(at);
        locked(at[0] + from.getWidth() / 2f);
    }

    private void begin(int next, float x) {
        boolean fresh = !showing();
        settle();
        phase = next;
        wave.held = next == HELD;
        setVisibility(VISIBLE);
        setKeepScreenOn(next != REVIEW);
        ending = DONE;
        if (!fresh) return;
        wave.clear();
        keyMark.starts(Mark.STOP);
        under.animate().alpha(0).setDuration(100).setInterpolator(PageMotion.LEAVE).start();
        if (next != REVIEW && isAttachedToWindow() && getWidth() > 0) reveal(x);
        // Its first time it has no size yet.
        else if (next != REVIEW && ValueAnimator.areAnimatorsEnabled()) {
            setAlpha(0);
            post(() -> {
                setAlpha(1);
                if (showing() && isAttachedToWindow() && getWidth() > 0) reveal(x);
            });
        }
    }

    /** Spreads out from the microphone. */
    private void reveal(float x) {
        int[] at = new int[2];
        getLocationOnScreen(at);
        int from = Math.round(Math.max(0, Math.min(getWidth(), x - at[0])));
        arriving = ViewAnimationUtils.createCircularReveal(this, from, getHeight() / 2, dp(20), Math.max(from, getWidth() - from) + dp(24));
        arriving.setDuration(300);
        arriving.setInterpolator(PageMotion.ENTER);
        arriving.start();
    }

    /** Ends whatever still moves, with everything in its place. */
    private void settle() {
        if (arriving != null) arriving.cancel();
        arriving = null;
        going = false;
        under.animate().cancel();
        under.animate().setStartDelay(0);
        animate().setStartDelay(0);
        under.setAlpha(0);
        for (View part : new View[]{this, trash, pill, key, send}) {
            part.animate().cancel();
            part.setAlpha(1);
            part.setScaleX(1);
            part.setScaleY(1);
            part.setTranslationY(0);
        }
        trashMark.lid = 0;
        trash.invalidate();
        leaving = false;
    }

    /** The room of the button in the pill, which the sound gives way to. */
    private void widen(int to, boolean moving) {
        if (widening != null) widening.cancel();
        widening = null;
        int from = key.getLayoutParams().width;
        if (!moving || !ValueAnimator.areAnimatorsEnabled()) {
            room(to);
            return;
        }
        widening = ValueAnimator.ofInt(from, to);
        widening.setDuration(200);
        widening.setInterpolator(PageMotion.SETTLE);
        widening.addUpdateListener(step -> room((Integer)step.getAnimatedValue()));
        widening.start();
    }

    private void room(int width) {
        ViewGroup.LayoutParams params = key.getLayoutParams();
        params.width = width;
        key.setLayoutParams(params);
        key.setVisibility(width == 0 ? INVISIBLE : VISIBLE);
        wave.setPadding(dp(16) * (dp(48) - width) / dp(48), 0, 0, 0);
    }

    private void buttons(boolean moving) {
        widen(dp(48), moving);
        boolean comes = send.getVisibility() != VISIBLE;
        send.setVisibility(VISIBLE);
        if (!moving) return;
        pop(key);
        if (comes) pop(send);
    }

    private static void pop(View view) {
        view.setScaleX(0);
        view.setScaleY(0);
        view.animate().scaleX(1).scaleY(1).setDuration(250).setInterpolator(PageMotion.ENTER).start();
    }

    private void mark(int kind, String name) {
        keyMark.become(kind);
        key.setContentDescription(name);
        key.invalidate();
    }

    /** How far the finger went towards the bin and the lock, from 0 to 1. */
    void slid(float away, float up, boolean leaving) {
        if (leaving != this.leaving) {
            this.leaving = leaving;
            performHapticFeedback(android.os.Build.VERSION.SDK_INT < 34 ? HapticFeedbackConstants.CLOCK_TICK
                    : leaving ? HapticFeedbackConstants.GESTURE_THRESHOLD_ACTIVATE : HapticFeedbackConstants.GESTURE_THRESHOLD_DEACTIVATE);
            trash.animate().scaleX(leaving ? 1.3f : 1).scaleY(leaving ? 1.3f : 1).setDuration(150)
                    .setInterpolator(PageMotion.SETTLE).start();
        }
        trashMark.color = leaving ? palette.danger : quiet;
        trashMark.lid = away;
        trash.invalidate();
        wave.leaving = leaving;
        wave.away = away;
        wave.invalidate();
        lock.up = up;
        lock.invalidateSelf();
        halo.away = away;
        halo.up = up;
        halo.invalidateSelf();
    }

    /** What was heard since the last time, 0 to 1, and the time so far. */
    void heard(float level, String clock) {
        wave.add(level);
        halo.level = level;
        clock(clock);
    }

    void clock(String text) {
        if (text.contentEquals(time.getText())) return;
        time.setText(text);
        if (phase != REVIEW) time.setContentDescription("Recording, " + text);
        else time.setContentDescription(null);
    }

    /** Stopped: {@code heights} are its bars from 0 to 100. */
    void review(byte[] heights, String length) {
        begin(REVIEW, 0);
        unlock(false);
        slid(0, 0, false);
        buttons(true);
        wave.done(heights);
        clock(length);
        playing(false, 0, length);
    }

    void playing(boolean on, float part, String clock) {
        int kind = on ? Mark.PAUSE : Mark.PLAY;
        if (keyMark.kind != kind) mark(kind, on ? "Pause recording" : "Play recording");
        wave.playing = on;
        wave.played(part);
        clock(clock);
    }

    /** How {@link #hide} is going to look, where the finger decided it and not a button here. */
    void ends(int how) { ending = how; }

    void hide() {
        unlock(false);
        setKeepScreenOn(false);
        if (!showing() || !isAttachedToWindow() || !ValueAnimator.areAnimatorsEnabled()) {
            gone();
            return;
        }
        int how = ending;
        settle();
        going = true;
        under.animate().alpha(1).setStartDelay(how == DELETED ? 150 : 50).setDuration(150).setInterpolator(PageMotion.ENTER).start();
        if (how == DELETED) {
            // Everything is drawn into the bin, whose lid closes on it.
            trashMark.color = palette.danger;
            trashMark.lid = 1;
            boolean rtl = getLayoutDirection() == LAYOUT_DIRECTION_RTL;
            pill.setPivotX(rtl ? pill.getWidth() + dp(24) : -dp(24));
            pill.setPivotY(pill.getHeight() / 2f);
            pill.animate().scaleX(0).scaleY(.3f).alpha(.4f).setDuration(200).setInterpolator(PageMotion.LEAVE).start();
            send.animate().alpha(0).setDuration(100).start();
            ValueAnimator lid = ValueAnimator.ofFloat(1, 0);
            lid.setStartDelay(150);
            lid.setDuration(100);
            lid.addUpdateListener(step -> {
                trashMark.lid = (Float)step.getAnimatedValue();
                trash.invalidate();
            });
            lid.start();
            animate().alpha(0).setStartDelay(200).setDuration(100);
        } else if (how == SENT) animate().alpha(0).translationY(-dp(36)).scaleX(.92f).scaleY(.92f).setStartDelay(0).setDuration(200);
        else animate().alpha(0).setStartDelay(0).setDuration(150);
        animate().setInterpolator(PageMotion.LEAVE).setListener(new AnimatorListenerAdapter() {
            private boolean cancelled;
            @Override public void onAnimationCancel(Animator animation) { cancelled = true; }
            @Override public void onAnimationEnd(Animator animation) {
                animate().setListener(null);
                if (!cancelled) gone();
            }
        }).start();
    }

    private void gone() {
        settle();
        pill.setPivotX(pill.getWidth() / 2f);
        trashMark.color = quiet;
        ending = DONE;
        under.setAlpha(1);
        setVisibility(GONE);
        wave.clear();
    }

    /** {@code snaps} when the finger reached the lock, which is seen to close. */
    private void unlock(boolean snaps) {
        if (window == null) return;
        ViewGroup over = window;
        window = null;
        over.getOverlay().remove(halo);
        if (!snaps || !ValueAnimator.areAnimatorsEnabled()) {
            over.getOverlay().remove(lock);
            return;
        }
        ValueAnimator shut = ValueAnimator.ofFloat(0, 1);
        shut.setDuration(300);
        shut.addUpdateListener(step -> {
            lock.shut = (Float)step.getAnimatedValue();
            lock.invalidateSelf();
        });
        shut.addListener(new AnimatorListenerAdapter() {
            @Override public void onAnimationEnd(Animator animation) { over.getOverlay().remove(lock); }
        });
        shut.start();
    }

    @Override protected void onDetachedFromWindow() {
        unlock(false);
        if (going) gone();
        super.onDetachedFromWindow();
    }

    /** The sound: while recording the newest on the end side, moving along; afterwards all of it. */
    private static final class Wave extends View {
        private static final int KEPT = 160;
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final float wide, gap;
        private final float[] levels = new float[KEPT];
        private int count;
        private long last;
        private final TextPaint words = new TextPaint(Paint.ANTI_ALIAS_FLAG);
        private byte[] whole;
        private boolean reviewed;
        private long since;
        private float played, shown;
        int color;
        boolean held, leaving, playing;
        float away;

        Wave(Context context, float density) {
            super(context);
            wide = 3 * density;
            gap = 2 * density;
            words.setTextSize(android.util.TypedValue.applyDimension(android.util.TypedValue.COMPLEX_UNIT_SP, 14,
                    context.getResources().getDisplayMetrics()));
            setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        }

        void clear() {
            count = 0;
            whole = null;
            reviewed = playing = false;
            played = shown = 0;
            invalidate();
        }

        void add(float level) {
            levels[count++ % KEPT] = level;
            last = SystemClock.uptimeMillis();
            invalidate();
        }

        void done(byte[] heights) {
            whole = heights;
            reviewed = true;
            played = shown = 0;
            since = SystemClock.uptimeMillis();
            invalidate();
        }

        void played(float part) {
            played = Math.max(0, Math.min(1, part));
            invalidate();
        }

        private static float eased(float part) {
            float left = 1 - Math.max(0, Math.min(1, part));
            return 1 - left * left * left;
        }

        @Override protected void onDraw(Canvas canvas) {
            boolean rtl = getLayoutDirection() == LAYOUT_DIRECTION_RTL;
            int save = canvas.save();
            if (rtl) canvas.scale(-1, 1, getWidth() / 2f, 0);
            boolean on = reviewed ? all(canvas) : live(canvas);
            canvas.restoreToCount(save);
            if (held && !reviewed) hint(canvas, rtl);
            if (on) postInvalidateOnAnimation();
        }

        /** Everything that was said: the bars rise one after another, and those being heard stand out. */
        private boolean all(Canvas canvas) {
            boolean moves = ValueAnimator.areAnimatorsEnabled();
            float start = getPaddingLeft(), room = getWidth() - start, middle = getHeight() / 2f, most = getHeight() * .56f;
            // The place comes in steps; it is seen to glide. Back to the start it runs quickly.
            shown = moves && Math.abs(played - shown) > .002f ? shown + (played - shown) * .25f : played;
            float risen = moves ? (SystemClock.uptimeMillis() - since) / 400f : 2;
            int bars = whole == null ? VoiceRecorder.BARS : whole.length;
            float step = room / bars, thick = step * .6f;
            paint.setColor(color);
            for (int i = 0; i < bars; i++) {
                float level = whole == null ? 0 : whole[i] / 100f, at = (i + .5f) / bars;
                float tall = Math.max(thick, most * level * eased(risen - at * .6f));
                if (playing) tall += Math.max(0, 1 - Math.abs(at - shown) * 14) * most * .22f * level;
                float left = start + i * step;
                paint.setAlpha(90 + Math.round(165 * Math.max(0, Math.min(1, shown * bars - i))));
                canvas.drawRoundRect(left, middle - tall / 2, left + thick, middle + tall / 2, thick / 2, thick / 2, paint);
            }
            return moves && (risen < 1.6f || shown != played);
        }

        private boolean live(Canvas canvas) {
            float start = getPaddingLeft(), end = getWidth(), middle = getHeight() / 2f, most = getHeight() * .6f;
            canvas.clipRect(start, 0, end, getHeight());
            // Between two sounds the row glides on by one bar, and the newest grows to its height.
            boolean moves = ValueAnimator.areAnimatorsEnabled() && count > 0;
            float on = moves ? Math.min(1, (SystemClock.uptimeMillis() - last) / (float)VoiceRecorder.SAMPLE_MILLIS) : 1;
            paint.setColor(color);
            float right = end + (1 - on) * (wide + gap);
            for (int i = 0; right > start; i++, right -= wide + gap) {
                boolean heard = i < Math.min(count, KEPT);
                // While the hint stands there only what was heard is drawn.
                if (!heard && held) break;
                float level = heard ? levels[(count - 1 - i) % KEPT] * (i == 0 ? eased(on) : 1) : 0;
                float tall = Math.max(wide, most * level);
                paint.setAlpha(!heard ? 90 : leaving ? 70 : 255);
                canvas.drawRoundRect(right - wide, middle - tall / 2, right, middle + tall / 2, wide / 2, wide / 2, paint);
            }
            return moves && on < 1;
        }

        /** What sliding does, until the sound takes its place. It goes along with the finger. */
        private void hint(Canvas canvas, boolean rtl) {
            String text = leaving ? "Release to cancel" : rtl ? "Slide to cancel  \u203a" : "\u2039  Slide to cancel";
            float width = words.measureText(text), start = getPaddingLeft();
            float free = getWidth() - start - width - Math.min(count, KEPT) * (wide + gap);
            float seen = leaving ? 1 : Math.max(0, Math.min(1, free / (24 * wide / 3)));
            if (seen == 0) return;
            float sway = leaving ? 0 : away * 8 * wide / 3;
            words.setColor(color);
            words.setAlpha(Math.round(255 * seen));
            float x = rtl ? getWidth() - start - width + sway : start - sway;
            canvas.drawText(text, x, getHeight() / 2f - (words.ascent() + words.descent()) / 2, words);
        }
    }

    /** The drawings of the buttons, in the middle of whatever they are the ground of. */
    private static final class Mark extends Drawable {
        static final int TRASH = 0, STOP = 1, PLAY = 2, PAUSE = 3;
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path path = new Path();
        private final int size;
        private static final int TURN_MS = 200;
        private int was;
        private long since;
        int kind, color;
        /** How far the lid of the bin is open, from 0 to 1. */
        float lid;

        /** It is this one, with nothing seen to change. */
        void starts(int next) {
            kind = next;
            since = 0;
        }

        void become(int next) {
            if (next == kind) return;
            was = kind;
            kind = next;
            since = SystemClock.uptimeMillis();
            invalidateSelf();
        }

        Mark(int kind, int size) {
            this.kind = kind;
            this.size = size;
        }

        @Override public void draw(Canvas canvas) {
            float turned = since == 0 || !ValueAnimator.areAnimatorsEnabled() ? 1
                    : Math.min(1, (SystemClock.uptimeMillis() - since) / (float)TURN_MS);
            if (turned < 1) draw(canvas, was, 1 - turned);
            draw(canvas, kind, turned);
            if (turned < 1) invalidateSelf();
        }

        /** One of them, as much of it as is there. */
        private void draw(Canvas canvas, int kind, float there) {
            if (there <= 0) return;
            Rect area = getBounds();
            float u = size / 24f * (.5f + .5f * there);
            int save = canvas.save();
            canvas.translate(area.exactCenterX() - 12 * u, area.exactCenterY() - 12 * u);
            canvas.scale(u, u);
            paint.setColor(color);
            paint.setAlpha(Math.round(paint.getAlpha() * there));
            paint.setStyle(Paint.Style.FILL);
            path.reset();
            if (kind == STOP) canvas.drawRoundRect(4, 4, 20, 20, 4, 4, paint);
            else if (kind == PAUSE) {
                canvas.drawRoundRect(5, 4, 10, 20, 1.5f, 1.5f, paint);
                canvas.drawRoundRect(14, 4, 19, 20, 1.5f, 1.5f, paint);
            } else if (kind == PLAY) {
                path.moveTo(6, 3);
                path.lineTo(21, 12);
                path.lineTo(6, 21);
                path.close();
                canvas.drawPath(path, paint);
            } else {
                paint.setStyle(Paint.Style.STROKE);
                paint.setStrokeWidth(2);
                paint.setStrokeCap(Paint.Cap.ROUND);
                paint.setStrokeJoin(Paint.Join.ROUND);
                path.moveTo(3, 6);
                path.lineTo(21, 6);
                path.moveTo(9, 6);
                path.lineTo(9, 3);
                path.lineTo(15, 3);
                path.lineTo(15, 6);
                int body = canvas.save();
                canvas.rotate(-28 * lid, 3, 6);
                canvas.translate(0, -1.5f * lid);
                canvas.drawPath(path, paint);
                canvas.restoreToCount(body);
                path.reset();
                path.moveTo(5.5f, 6);
                path.lineTo(6.5f, 21);
                path.lineTo(17.5f, 21);
                path.lineTo(18.5f, 6);
                path.moveTo(10, 11);
                path.lineTo(10, 16.5f);
                path.moveTo(14, 11);
                path.lineTo(14, 16.5f);
                canvas.drawPath(path, paint);
            }
            canvas.restoreToCount(save);
        }

        @Override public void setAlpha(int alpha) {}
        @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
        @Override @SuppressWarnings("deprecation") public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }

    /** The lock above a held finger, over the messages: it closes as the finger nears it. */
    private static final class Lock extends Drawable {
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final RectF shape = new RectF();
        private final Palette palette;
        private final float d;
        private long since;
        int color;
        /** How near the finger is, and how far it has gone since it locked, from 0 to 1. */
        float up, shut;

        Lock(Palette palette, float density) {
            this.palette = palette;
            d = density;
        }

        void place(View window, float x, float y) {
            up = shut = 0;
            since = SystemClock.uptimeMillis();
            float middle = Math.max(28 * d, Math.min(window.getWidth() - 28 * d, x));
            float bottom = y - 44 * d;
            setBounds(Math.round(middle - 24 * d), Math.round(bottom - 88 * d), Math.round(middle + 24 * d), Math.round(bottom));
        }

        @Override public void draw(Canvas canvas) {
            Rect area = getBounds();
            boolean moves = ValueAnimator.areAnimatorsEnabled();
            float x = area.exactCenterX(), near = shut > 0 ? 1 : Math.max(0, Math.min(1, up));
            long age = SystemClock.uptimeMillis() - since;
            // The arrow nods three times to say where to; more would only distract.
            boolean nods = moves && age < 2400;
            float here = moves ? Math.min(1, age / 200f) : 1, seen = here * (shut > .5f ? 2 - 2 * shut : 1);
            int save = canvas.save();
            // It comes up from the finger, and once locked it jumps and is gone.
            canvas.translate(0, (1 - here) * (1 - here) * 32 * d);
            float jump = 1 + (float)Math.sin(Math.min(1, shut * 2) * Math.PI) * .18f;
            canvas.scale(jump, jump, x, area.top + 26 * d);
            if (seen < 1) canvas.saveLayerAlpha(area.left - 12 * d, area.top - 12 * d, area.right + 12 * d, area.bottom + 12 * d, Math.round(255 * seen));
            // The pill gets shorter as the finger comes up to the lock.
            shape.set(area.left + 2 * d, area.top + 2 * d, area.right - 2 * d, area.bottom - 2 * d - near * 40 * d);
            paint.setStyle(Paint.Style.FILL);
            paint.setColor(palette.surface);
            paint.setShadowLayer(3 * d, 0, d, 0x40000000);
            canvas.drawRoundRect(shape, 22 * d, 22 * d, paint);
            paint.clearShadowLayer();
            float y = area.top + 26 * d, open = (1 - near) * 3 * d;
            paint.setColor(near > .6f ? color : palette.ink);
            canvas.drawRoundRect(x - 8 * d, y - 2 * d, x + 8 * d, y + 10 * d, 2.5f * d, 2.5f * d, paint);
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(2 * d);
            paint.setStrokeCap(Paint.Cap.ROUND);
            shape.set(x - 5 * d, y - 9 * d - open, x + 5 * d, y + d - open);
            canvas.drawArc(shape, 180, 180, false, paint);
            canvas.drawLine(x - 5 * d, y - 4 * d - open, x - 5 * d, y - 2 * d, paint);
            canvas.drawLine(x + 5 * d, y - 4 * d - open, x + 5 * d, y - 2 * d - open, paint);
            // An arrow that says which way, gone once the finger is under way.
            paint.setColor(palette.muted);
            paint.setAlpha(Math.round(255 * Math.max(0, 1 - near * 2)));
            float a = area.top + (62 - (nods ? 3 * (float)Math.sin(age * Math.PI / 400) : 0)) * d;
            canvas.drawLine(x - 5 * d, a + 5 * d, x, a, paint);
            canvas.drawLine(x + 5 * d, a + 5 * d, x, a, paint);
            canvas.restoreToCount(save);
            if (nods && shut == 0) invalidateSelf();
        }

        @Override public void setAlpha(int alpha) {}
        @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
        @Override @SuppressWarnings("deprecation") public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }

    /** Around the finger, as wide as the voice is loud. It goes where the finger goes. */
    private static final class Halo extends Drawable {
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final float d;
        private float x, y, wide;
        /** What it stays behind, so that the words there can be read. */
        private final View before;
        private final int[] at = new int[2];
        private final Path edge = new Path();
        private boolean rtl;
        private long since, last;
        int color;
        float level, away, up;

        Halo(View before, float density) {
            this.before = before;
            d = density;
        }

        void place(float atX, float atY, boolean mirrored) {
            x = atX;
            y = atY;
            rtl = mirrored;
            level = away = up = wide = 0;
            since = last = SystemClock.uptimeMillis();
            setBounds(0, Math.round(y - 220 * d), Math.round(x * 2 + 400 * d), Math.round(y + 100 * d));
        }

        @Override public void draw(Canvas canvas) {
            boolean moves = ValueAnimator.areAnimatorsEnabled();
            long now = SystemClock.uptimeMillis();
            // Quick to grow and slow to fall, whatever the screen's rate.
            float take = 1 - (float)Math.exp(-(now - last) / (level > wide ? 50f : 160f));
            last = now;
            wide = moves ? wide + (level - wide) * take : 0;
            float here = moves ? Math.min(1, (now - since) / 200f) : 1;
            float atX = x + (rtl ? 1 : -1) * Math.min(1, away) * 96 * d, atY = y - Math.min(1, up) * 72 * d;
            paint.setColor(color);
            before.getLocationInWindow(at);
            float round = before.getHeight() / 2f;
            edge.reset();
            edge.addRoundRect(at[0], at[1], at[0] + before.getWidth(), at[1] + before.getHeight(), round, round, Path.Direction.CW);
            int save = canvas.save();
            canvas.clipOutPath(edge);
            paint.setAlpha(46);
            canvas.drawCircle(atX, atY, (38 + 34 * wide) * d * here, paint);
            paint.setAlpha(80);
            canvas.drawCircle(atX, atY, (32 + 16 * wide) * d * here, paint);
            canvas.restoreToCount(save);
            if (moves) invalidateSelf();
        }

        @Override public void setAlpha(int alpha) {}
        @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
        @Override @SuppressWarnings("deprecation") public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }
}
