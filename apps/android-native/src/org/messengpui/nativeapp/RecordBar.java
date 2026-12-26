package org.messengpui.nativeapp;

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
import android.os.SystemClock;
import android.view.Gravity;
import android.view.View;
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

    private final float density;
    private final Palette palette;
    private final TextView trash, key, time, send;
    private final LinearLayout pill;
    private final GradientDrawable ground = new GradientDrawable();
    private final Wave wave;
    private final Mark trashMark, keyMark;
    private final Lock lock;
    private ViewGroup window;
    private int quiet, phase;

    RecordBar(Context context, Palette palette, float density, Control control) {
        super(context);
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
        trash.setOnClickListener(v -> control.discard());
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
        send.setOnClickListener(v -> control.send());
        addView(send, new LayoutParams(dp(48), dp(48)));
        lock = new Lock(palette, density);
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
        lock.color = value;
        invalidate();
    }

    boolean showing() { return getVisibility() == VISIBLE; }

    /** The microphone is held; {@code x} and {@code y} are where, in the window. */
    void held(float x, float y) {
        begin(HELD);
        key.setVisibility(GONE);
        send.setVisibility(INVISIBLE);
        wave.setPadding(dp(16), 0, 0, 0);
        if (window == null && getRootView() instanceof ViewGroup) {
            window = (ViewGroup)getRootView();
            lock.place(window, x, y);
            window.getOverlay().add(lock);
        }
    }

    /** It goes on without the finger. */
    void locked() {
        begin(LOCKED);
        unlock();
        slid(0, 0, false);
        key.setVisibility(VISIBLE);
        send.setVisibility(VISIBLE);
        wave.setPadding(0, 0, 0, 0);
        keyMark.kind = Mark.STOP;
        key.setContentDescription("Stop recording");
        key.invalidate();
        // A screen reader was on the microphone, which is covered now.
        key.performAccessibilityAction(AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS, null);
    }

    private void begin(int next) {
        if (!showing()) wave.clear();
        phase = next;
        setVisibility(VISIBLE);
        setKeepScreenOn(next != REVIEW);
    }

    /** How far the finger went towards the bin and the lock, from 0 to 1. */
    void slid(float away, float up, boolean leaving) {
        float grown = leaving ? 1.25f : 1 + away * .15f;
        trash.setScaleX(grown);
        trash.setScaleY(grown);
        int color = leaving ? palette.danger : quiet;
        if (trashMark.color != color) {
            trashMark.color = color;
            trash.invalidate();
        }
        pill.setAlpha(leaving ? .5f : 1 - away * .25f);
        lock.up = up;
        lock.invalidateSelf();
    }

    /** What was heard since the last time, 0 to 1, and the time so far. */
    void heard(float level, String clock) {
        wave.add(level);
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
        begin(REVIEW);
        unlock();
        slid(0, 0, false);
        key.setVisibility(VISIBLE);
        send.setVisibility(VISIBLE);
        wave.setPadding(0, 0, 0, 0);
        wave.done(heights);
        clock(length);
        playing(false, 0, length);
    }

    void playing(boolean on, float part, String clock) {
        int kind = on ? Mark.PAUSE : Mark.PLAY;
        if (keyMark.kind != kind) {
            keyMark.kind = kind;
            key.setContentDescription(on ? "Pause recording" : "Play recording");
            key.invalidate();
        }
        wave.played(part);
        clock(clock);
    }

    void hide() {
        unlock();
        setKeepScreenOn(false);
        setVisibility(GONE);
        wave.clear();
    }

    private void unlock() {
        if (window != null) window.getOverlay().remove(lock);
        window = null;
    }

    @Override protected void onDetachedFromWindow() {
        unlock();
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
        private VoiceBubble.Bars whole;
        int color;

        Wave(Context context, float density) {
            super(context);
            wide = 3 * density;
            gap = 2 * density;
            setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        }

        void clear() {
            count = 0;
            whole = null;
            invalidate();
        }

        void add(float level) {
            levels[count++ % KEPT] = level;
            last = SystemClock.uptimeMillis();
            invalidate();
        }

        void done(byte[] heights) {
            whole = new VoiceBubble.Bars(Math.round(wide * 9), Math.round(wide * .7f));
            whole.heights = heights;
            invalidate();
        }

        void played(float part) {
            if (whole != null) whole.setLevel(Math.round(10_000 * Math.max(0, Math.min(1, part))));
            invalidate();
        }

        @Override protected void onDraw(Canvas canvas) {
            boolean rtl = getLayoutDirection() == LAYOUT_DIRECTION_RTL;
            int save = canvas.save();
            if (rtl) canvas.scale(-1, 1, getWidth() / 2f, 0);
            float start = getPaddingLeft(), end = getWidth(), middle = getHeight() / 2f, most = getHeight() * .6f;
            if (whole != null) {
                whole.color = color;
                whole.setBounds((int)start, 0, (int)end, getHeight());
                whole.draw(canvas);
                canvas.restoreToCount(save);
                return;
            }
            canvas.clipRect(start, 0, end, getHeight());
            // Between two sounds the row glides on by one bar, and the newest grows to its height.
            boolean moves = ValueAnimator.areAnimatorsEnabled() && count > 0;
            float on = moves ? Math.min(1, (SystemClock.uptimeMillis() - last) / (float)VoiceRecorder.SAMPLE_MILLIS) : 1;
            paint.setColor(color);
            float right = end + (1 - on) * (wide + gap);
            for (int i = 0; right > start; i++, right -= wide + gap) {
                boolean heard = i < Math.min(count, KEPT);
                float level = heard ? levels[(count - 1 - i) % KEPT] * (i == 0 ? on : 1) : 0;
                float tall = Math.max(wide, most * level);
                paint.setAlpha(heard ? 255 : 90);
                canvas.drawRoundRect(right - wide, middle - tall / 2, right, middle + tall / 2, wide / 2, wide / 2, paint);
            }
            canvas.restoreToCount(save);
            if (moves && on < 1) postInvalidateOnAnimation();
        }
    }

    /** The drawings of the buttons, in the middle of whatever they are the ground of. */
    private static final class Mark extends Drawable {
        static final int TRASH = 0, STOP = 1, PLAY = 2, PAUSE = 3;
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path path = new Path();
        private final int size;
        int kind, color;

        Mark(int kind, int size) {
            this.kind = kind;
            this.size = size;
        }

        @Override public void draw(Canvas canvas) {
            Rect area = getBounds();
            float u = size / 24f;
            int save = canvas.save();
            canvas.translate(area.exactCenterX() - 12 * u, area.exactCenterY() - 12 * u);
            canvas.scale(u, u);
            paint.setColor(color);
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
        int color;
        float up;

        Lock(Palette palette, float density) {
            this.palette = palette;
            d = density;
        }

        void place(View window, float x, float y) {
            up = 0;
            float middle = Math.max(28 * d, Math.min(window.getWidth() - 28 * d, x));
            float bottom = y - 44 * d;
            setBounds(Math.round(middle - 24 * d), Math.round(bottom - 88 * d), Math.round(middle + 24 * d), Math.round(bottom));
        }

        @Override public void draw(Canvas canvas) {
            Rect area = getBounds();
            float x = area.exactCenterX(), near = Math.max(0, Math.min(1, up));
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
            float a = area.top + 62 * d;
            canvas.drawLine(x - 5 * d, a + 5 * d, x, a, paint);
            canvas.drawLine(x + 5 * d, a + 5 * d, x, a, paint);
        }

        @Override public void setAlpha(int alpha) {}
        @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
        @Override @SuppressWarnings("deprecation") public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }
}
