package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.app.Activity;
import android.content.res.ColorStateList;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.view.Gravity;
import android.view.View;
import android.widget.FrameLayout;
import android.widget.ProgressBar;
import android.widget.TextView;

/** What a song is doing: play, a turning ring while it is still coming, and bars that dance to it while it plays. */
final class SongMark extends FrameLayout {
    private final TextView glyph;
    private final ProgressBar ring;
    private final Bars bars;

    SongMark(Activity activity, Palette palette, int size) {
        super(activity);
        glyph = ScreenParts.text(activity, "♪", Math.min(16, size), palette.link);
        ScreenParts.inCenter(glyph);
        glyph.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        addView(glyph, new LayoutParams(-1, -1));
        int wide = ScreenParts.dp(activity, size);
        ring = new ProgressBar(activity);
        ring.setIndeterminateTintList(ColorStateList.valueOf(palette.link));
        ring.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        addView(ring, new LayoutParams(wide, wide, Gravity.CENTER));
        bars = new Bars(activity, palette.link);
        addView(bars, new LayoutParams(wide, wide, Gravity.CENTER));
        still();
    }

    /** Only says that there is a song. */
    void still() {
        ring.setVisibility(GONE);
        bars.setVisibility(GONE);
        glyph.setText("♪");
        glyph.setVisibility(VISIBLE);
    }

    void show(int state) {
        ring.setVisibility(state == NoteSong.LOADING ? VISIBLE : GONE);
        bars.setVisibility(state == NoteSong.PLAYING ? VISIBLE : GONE);
        glyph.setText("▶");
        glyph.setVisibility(state == NoteSong.PAUSED ? VISIBLE : GONE);
    }

    /** How strong the tones are this moment, by {@link SongBands}; null is silence. */
    void hear(float[] bands) { bars.hear(bands); }

    static String says(int state) {
        return state == NoteSong.LOADING ? "Loading" : state == NoteSong.PLAYING ? "Pause" : "Play";
    }

    /** One bar for each band, low tones first: up at once with a beat, and down slower. */
    private static final class Bars extends View {
        private static final int COUNT = SongBands.COUNT;
        private static final float LEAST = 0.18f;

        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final float[] wanted = {0.4f, 0.8f, 0.6f, 0.3f}, tall = wanted.clone();

        Bars(Activity activity, int color) {
            super(activity);
            paint.setColor(color);
            setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        }

        void hear(float[] bands) {
            // They stand still for those who turned motion off.
            if (!ValueAnimator.areAnimatorsEnabled()) return;
            for (int i = 0; i < COUNT; i++) wanted[i] = LEAST + (1 - LEAST) * (bands == null ? 0 : bands[i]);
            if (getVisibility() == VISIBLE) invalidate();
        }

        @Override protected void onDraw(Canvas canvas) {
            float each = getWidth() / (float) COUNT, thick = each * 0.6f, middle = getHeight() / 2f;
            boolean moves = false;
            for (int i = 0; i < COUNT; i++) {
                float step = wanted[i] - tall[i];
                tall[i] += step * (step > 0 ? 0.5f : 0.2f);
                moves |= Math.abs(step) > 0.02f;
                float x = each * (i + 0.5f), half = Math.max(thick / 2, middle * tall[i]);
                canvas.drawRoundRect(x - thick / 2, middle - half, x + thick / 2, middle + half, thick / 2, thick / 2, paint);
            }
            if (moves) postInvalidateOnAnimation();
        }
    }
}
