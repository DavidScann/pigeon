package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Picture;
import android.graphics.drawable.BitmapDrawable;
import android.view.View;
import android.view.animation.Interpolator;
import android.view.animation.PathInterpolator;

/**
 * How pages, messages and the held message's screen move. All of it follows the phone's own setting for
 * animations, moves layers that are already drawn, and ends by itself.
 *
 * <p>A page is one view tree that is filled anew, so the page before it is kept as a picture over it, which
 * then fades. In Messenger a chat fades in over the list; the small step sideways is this client's own.
 */
final class PageMotion {
    static final int PAGE_MS = 220, TAB_MS = 140, ROW_MS = 200, SHEET_MS = 200, SENT_MS = 120;
    private static final Interpolator SETTLE = new PathInterpolator(0.2f, 0, 0, 1);

    private PageMotion() {}

    static boolean allowed() { return ValueAnimator.areAnimatorsEnabled(); }

    /**
     * Lays a picture of {@code screen} over it. {@code ground} is the window's color behind it. What is
     * returned starts the change; {@code from} is 1 for a page from the end side, -1 for the start side.
     */
    static Runnable leave(View screen, int ground, int from) {
        int width = screen.getWidth(), height = screen.getHeight();
        if (!allowed() || width <= 0 || height <= 0 || !screen.isAttachedToWindow()) return null;
        BitmapDrawable still = android.os.Build.VERSION.SDK_INT < 28 ? null : still(screen, ground, width, height);
        if (still != null) screen.getOverlay().add(still);
        boolean mirrored = screen.getLayoutDirection() == View.LAYOUT_DIRECTION_RTL;
        float step = from * (mirrored ? -1 : 1) * 28 * screen.getResources().getDisplayMetrics().density;
        return () -> {
            ValueAnimator fade = ValueAnimator.ofFloat(0, 1).setDuration(from == 0 ? TAB_MS : PAGE_MS);
            fade.setInterpolator(SETTLE);
            View[] pages = pages(screen);
            for (View page : pages) {
                page.setTranslationX(step);
                if (still == null) page.setAlpha(0);
            }
            fade.addUpdateListener(at -> {
                float done = (Float) at.getAnimatedValue();
                for (View page : pages) {
                    page.setTranslationX(step * (1 - done));
                    if (still == null) page.setAlpha(done);
                }
                if (still != null) still.setAlpha(Math.round(255 * (1 - done)));
            });
            fade.addListener(new android.animation.AnimatorListenerAdapter() {
                @Override public void onAnimationEnd(android.animation.Animator ended) {
                    for (View page : pages) {
                        page.setTranslationX(0);
                        page.setAlpha(1);
                    }
                    if (still == null) return;
                    screen.getOverlay().remove(still);
                }
            });
            fade.start();
        };
    }

    private static View[] pages(View screen) {
        android.view.ViewGroup group = (android.view.ViewGroup) screen;
        View[] pages = new View[group.getChildCount()];
        for (int i = 0; i < pages.length; i++) pages[i] = group.getChildAt(i);
        return pages;
    }

    /** Drawn by the graphics chip, so that pictures kept there can be in it and nothing is copied back. */
    @android.annotation.TargetApi(28)
    private static BitmapDrawable still(View screen, int ground, int width, int height) {
        try {
            Picture drawn = new Picture();
            Canvas canvas = drawn.beginRecording(width, height);
            canvas.drawColor(ground);
            screen.draw(canvas);
            drawn.endRecording();
            Bitmap made = Bitmap.createBitmap(drawn, width, height, Bitmap.Config.HARDWARE);
            BitmapDrawable still = new BitmapDrawable(screen.getResources(), made);
            still.setBounds(0, 0, width, height);
            return still;
        } catch (RuntimeException | OutOfMemoryError refused) { return null; }
    }

    /** A message just sent is there at once, from its first frame; it only settles the last few steps. */
    static void sent(View row) {
        if (!allowed()) return;
        row.setTranslationY(10 * row.getResources().getDisplayMetrics().density);
        row.animate().translationY(0).setDuration(SENT_MS)
                .setInterpolator(new android.view.animation.DecelerateInterpolator())
                .withEndAction(() -> row.setTranslationY(0));
    }

    /** A message rises a little into its place. */
    static void arrive(View row) {
        if (!allowed()) return;
        row.setAlpha(0);
        row.setTranslationY(20 * row.getResources().getDisplayMetrics().density);
        row.animate().alpha(1).translationY(0).setDuration(ROW_MS).setInterpolator(SETTLE)
                // Also when the row is taken for another message meanwhile.
                .withEndAction(() -> { row.setAlpha(1); row.setTranslationY(0); });
    }

    static void rise(View shade, View pill, View panel) {
        if (!allowed()) return;
        float unit = shade.getResources().getDisplayMetrics().density;
        shade.setAlpha(0);
        shade.animate().alpha(1).setDuration(SHEET_MS);
        pill.setAlpha(0);
        pill.setScaleX(0.8f);
        pill.setScaleY(0.8f);
        pill.animate().alpha(1).scaleX(1).scaleY(1).setDuration(SHEET_MS).setInterpolator(SETTLE);
        panel.setTranslationY(120 * unit);
        panel.animate().translationY(0).setDuration(SHEET_MS).setInterpolator(SETTLE);
    }
}
