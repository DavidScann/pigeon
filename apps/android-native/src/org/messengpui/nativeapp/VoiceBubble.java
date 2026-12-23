package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.SeekBar;
import android.widget.TextView;

/**
 * A voice message in its bubble: play or pause, a bar that moves and can be dragged, the time and the speed.
 * It holds no player: {@link VoicePlayer} shows it what it has. Its size does not change with what it shows,
 * so the list never moves under it.
 */
final class VoiceBubble extends LinearLayout implements VoicePlayer.Bubble {
    /** What the presses ask for, set anew each time the row is bound. */
    interface Control {
        void press();
        /** Moved to this part of the message. */
        void seek(float part);
        void faster();
    }

    private static final int STEPS = 1000;

    private final float density;
    final TextView play;
    final SeekBar bar;
    final TextView time;
    final TextView speed;
    private final GradientDrawable ground = new GradientDrawable();
    private final Glyph glyph = new Glyph();
    private final Bars bars;
    private final Dot dot;
    private Control control;
    private boolean scrubbing;
    private int length;
    private String noun = "voice message", before = "", after = "";

    VoiceBubble(Context context) {
        super(context);
        density = context.getResources().getDisplayMetrics().density;
        setGravity(Gravity.CENTER_VERTICAL);
        setPadding(dp(4), dp(2), dp(4), dp(2));
        setFocusable(true);
        ground.setCornerRadius(dp(19));
        setBackground(ground);
        play = button(context);
        play.setBackground(glyph);
        addView(play, new LayoutParams(dp(48), dp(48)));
        LinearLayout middle = new LinearLayout(context);
        middle.setOrientation(VERTICAL);
        bar = new SeekBar(context);
        bars = new Bars(dp(24), dp(2));
        dot = new Dot(dp(12));
        bar.setMax(STEPS);
        bar.setProgressDrawable(bars);
        bar.setThumb(dot);
        bar.setSplitTrack(false);
        bar.setPadding(dp(8), 0, dp(8), 0);
        bar.setContentDescription("Playback position");
        middle.addView(bar, new LayoutParams(-1, dp(48)));
        time = new TextView(context);
        time.setTextSize(12);
        time.setPaddingRelative(dp(8), 0, 0, dp(4));
        time.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        // The column's width, so that a new time does not lay the list out again.
        LayoutParams under = new LayoutParams(-1, -2);
        under.topMargin = -dp(8);
        middle.addView(time, under);
        addView(middle, new LayoutParams(0, -2, 1));
        speed = button(context);
        speed.setTextSize(13);
        speed.setGravity(Gravity.CENTER);
        speed.setMinWidth(dp(48));
        speed.setMinHeight(dp(48));
        addView(speed, new LayoutParams(-2, -2));
        play.setOnClickListener(v -> { if (control != null) control.press(); });
        speed.setOnClickListener(v -> { if (control != null) control.faster(); });
        bar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            public void onStartTrackingTouch(SeekBar seek) { scrubbing = true; }
            public void onProgressChanged(SeekBar seek, int value, boolean fromUser) {
                if (!fromUser) return;
                bars.setLevel(value * 10000 / STEPS);
                if (!scrubbing && control != null) control.seek(value / (float)STEPS); // a key or TalkBack
            }
            public void onStopTrackingTouch(SeekBar seek) {
                scrubbing = false;
                if (control != null) control.seek(seek.getProgress() / (float)STEPS);
            }
        });
    }

    @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }

    private static TextView button(Context context) {
        TextView button = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        button.setFocusable(true);
        return button;
    }

    /** As wide on any row, and narrow enough for a small screen beside a sender's picture. */
    static int width(Context context) {
        float density = context.getResources().getDisplayMetrics().density;
        return Math.min(Math.round(280 * density),
                context.getResources().getDisplayMetrics().widthPixels - Math.round(84 * density));
    }

    void style(int bubble, int ink) {
        ground.setColor(bubble);
        glyph.paint.setColor(ink);
        bars.color = ink;
        dot.paint.setColor(ink);
        time.setTextColor(ink);
        speed.setTextColor(ink);
    }

    /** Stands a reply off what it quotes, in the row's own color. */
    void ring(int width, int color) { ground.setStroke(width, color); }

    /** Whether a point of this view is on the bar, where a drag moves the place and not the message. */
    boolean onBar(float x, float y) {
        View column = (View)bar.getParent();
        return bar.isEnabled() && x >= column.getLeft() && x < column.getRight()
                && y >= column.getTop() + bar.getTop() && y < column.getTop() + bar.getBottom();
    }

    /**
     * A new message for this row. {@code heights} are its bars or null for a plain line; TalkBack hears
     * {@code said}, then what it is and how long, then {@code told}.
     */
    void message(String what, byte[] heights, String said, String told, Control next) {
        noun = what;
        before = said;
        after = told;
        control = next;
        scrubbing = false;
        bars.heights = heights;
    }

    void shape(byte[] heights) {
        bars.heights = heights;
        bars.invalidateSelf();
    }

    @Override public void show(int phase, int position, int duration, float rate) {
        length = duration;
        boolean current = phase == VoicePlayer.LOADING || phase == VoicePlayer.PLAYING || phase == VoicePlayer.PAUSED;
        glyph.phase = phase;
        glyph.invalidateSelf();
        String name = phase == VoicePlayer.PLAYING ? "Pause " + noun
                : phase == VoicePlayer.LOADING ? "Loading " + noun + ". Cancel" : "Play " + noun;
        if (!name.contentEquals(String.valueOf(play.getContentDescription()))) play.setContentDescription(name);
        String clock = phase == VoicePlayer.FAILED ? "Can't play" : phase == VoicePlayer.LOADING ? "Loading…"
                : phase != VoicePlayer.IDLE ? VoicePlayer.clock(position)
                : duration > 0 ? VoicePlayer.clock(duration) : "--:--";
        if (!clock.contentEquals(time.getText())) time.setText(clock);
        bar.setEnabled(current);
        if (!scrubbing) {
            int at = current && duration > 0 ? (int)(Math.min(position, duration) * (long)STEPS / duration) : 0;
            bar.setProgress(at);
            bars.setLevel(at * 10000 / STEPS);
        }
        // Kept in the layout, so that nothing moves when it appears.
        speed.setVisibility(current ? View.VISIBLE : View.INVISIBLE);
        String factor = rate == (int)rate ? Integer.toString((int)rate) : Float.toString(rate);
        // Only on a change: setting a text lays the list out again, and this runs ten times a second.
        if (!(factor + "×").contentEquals(speed.getText())) {
            speed.setText(factor + "×");
            speed.setContentDescription("Playback speed " + factor);
        }
        String said = before + (noun.equals("audio") ? "Audio" : "Voice message")
                + (length > 0 ? ", " + VoicePlayer.clock(length) : "")
                + (phase == VoicePlayer.FAILED ? ". Can't play" : "") + after;
        if (!said.contentEquals(String.valueOf(getContentDescription()))) setContentDescription(said);
    }

    private int dp(int value) { return Math.round(value * density); }

    /** The sound's shape, or a plain line, with what has played drawn strong. Right to left mirrors it. */
    static final class Bars extends Drawable {
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final int height, line;
        byte[] heights;
        int color;
        private int level;

        Bars(int height, int line) {
            this.height = height;
            this.line = line;
        }

        /** Kept here as well: a drawable tells its owner only of a change it was given. */
        @Override protected boolean onLevelChange(int value) {
            level = value;
            invalidateSelf();
            return true;
        }

        @Override public void draw(Canvas canvas) {
            Rect area = getBounds();
            float width = area.width(), middle = area.exactCenterY(), played = area.left + width * level / 10000f;
            paint.setStyle(Paint.Style.FILL);
            int count = heights == null ? 1 : heights.length;
            float step = width / count;
            for (int i = 0; i < count; i++) {
                float tall = heights == null ? line : Math.max(line, height * heights[i] / 100f);
                float left = area.left + i * step, right = heights == null ? area.right : left + step * 0.6f;
                part(canvas, left, Math.min(right, played), middle, tall, 255);
                part(canvas, Math.max(left, played), right, middle, tall, 90);
            }
        }

        private void part(Canvas canvas, float left, float right, float middle, float tall, int strength) {
            if (right <= left) return;
            paint.setColor(color);
            paint.setAlpha(strength);
            canvas.drawRoundRect(left, middle - tall / 2, right, middle + tall / 2, line / 2f, line / 2f, paint);
        }

        @Override public void setAlpha(int alpha) {}
        @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
        @Override @SuppressWarnings("deprecation") public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }

    private static final class Dot extends Drawable {
        final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final int size;
        Dot(int size) { this.size = size; }
        @Override public int getIntrinsicWidth() { return size; }
        @Override public int getIntrinsicHeight() { return size; }
        @Override public void draw(Canvas canvas) {
            Rect area = getBounds();
            canvas.drawCircle(area.exactCenterX(), area.exactCenterY(), size / 2f, paint);
        }
        @Override public void setAlpha(int alpha) {}
        @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
        @Override @SuppressWarnings("deprecation") public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }

    /** The play button's mark: a triangle, two bars while playing, three still dots while loading. */
    private static final class Glyph extends Drawable {
        final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path arrow = new Path();
        int phase;

        @Override public void draw(Canvas canvas) {
            Rect area = getBounds();
            float r = Math.min(area.width(), area.height()) / 5f;
            float x = area.exactCenterX(), y = area.exactCenterY();
            paint.setStyle(Paint.Style.FILL);
            if (phase == VoicePlayer.PLAYING) {
                canvas.drawRoundRect(x - r * 0.8f, y - r, x - r * 0.2f, y + r, r * 0.15f, r * 0.15f, paint);
                canvas.drawRoundRect(x + r * 0.2f, y - r, x + r * 0.8f, y + r, r * 0.15f, r * 0.15f, paint);
            } else if (phase == VoicePlayer.LOADING) {
                for (int i = -1; i <= 1; i++) canvas.drawCircle(x + i * r * 0.8f, y, r * 0.22f, paint);
            } else {
                arrow.reset();
                arrow.moveTo(x - r * 0.6f, y - r);
                arrow.lineTo(x - r * 0.6f, y + r);
                arrow.lineTo(x + r, y);
                arrow.close();
                canvas.drawPath(arrow, paint);
            }
        }
        @Override public void setAlpha(int alpha) {}
        @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
        @Override @SuppressWarnings("deprecation") public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }
}
