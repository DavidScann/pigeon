package org.messengpui.nativeapp;

import android.animation.ObjectAnimator;
import android.animation.PropertyValuesHolder;
import android.animation.StateListAnimator;
import android.animation.ValueAnimator;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Picture;
import android.graphics.drawable.BitmapDrawable;
import android.view.View;
import android.view.ViewGroup;
import android.view.animation.Interpolator;
import android.view.animation.PathInterpolator;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import java.util.WeakHashMap;

/**
 * How pages, messages and the held message's screen move. All of it follows the phone's own setting for
 * animations, moves layers that are already drawn, and ends by itself.
 *
 * <p>A page is one view tree that is filled anew, so the page before it is kept as a picture over it, which
 * then fades. In Messenger a chat fades in over the list; the small step sideways is this client's own.
 */
final class PageMotion {
    static final int PAGE_MS = 220, TAB_MS = 140, ROW_MS = 200, SHEET_MS = 200, POP_MS = 150, PRESS_MS = 100;
    /**
     * Material 3's curves: what moves on the screen, what comes in, which is nearly there after a few frames, and
     * what leaves. Its times for small parts are 50 to 200 ms, and nothing here is longer but a whole page.
     */
    /** Material's curves: for what stays on the screen, what comes and what goes. */
    static final Interpolator SETTLE = new PathInterpolator(0.2f, 0, 0, 1),
            ENTER = new PathInterpolator(0.05f, 0.7f, 0.1f, 1), LEAVE = new PathInterpolator(0.3f, 0, 1, 1);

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

    /**
     * A new row at the foot of {@code rows}: it comes from under the message box and lifts the rows before it, so
     * nothing jumps. The list is already as it will stay, and only its drawing is late. Another row meanwhile adds
     * its height to what is left of the way.
     */
    static void arrive(ViewGroup rows, boolean own) {
        int last = rows.getChildCount() - 1;
        if (!allowed() || last < 0) return;
        View row = rows.getChildAt(last);
        Lift lift = LIFTS.get(rows);
        if (lift == null) LIFTS.put(rows, lift = new Lift());
        // Room was made for it: it is in its place at once, and only the rows before it still move.
        lift.there = lift.left < 0 ? row : null;
        lift.start(rows, Math.min(row.getHeight(), rows.getHeight() / 2f), 0);
        if (own) return;
        row.setAlpha(0);
        row.animate().alpha(1).setDuration(ROW_MS).setInterpolator(ENTER).withEndAction(() -> row.setAlpha(1));
    }

    /** Draws the rows this much higher, for something at their foot that is no row yet. The row that comes for it uses that room. */
    static void make(ViewGroup rows, float room) {
        Lift lift = LIFTS.get(rows);
        if (lift == null) LIFTS.put(rows, lift = new Lift());
        if (lift.way != null) lift.way.cancel();
        lift.there = null;
        lift.place(rows, -room);
    }

    /** Gives back what is left of that room, after {@code delay} milliseconds. */
    static void close(ViewGroup rows, int delay) {
        Lift lift = LIFTS.get(rows);
        if (lift == null || lift.left >= 0 || lift.there != null) return;
        if (allowed()) lift.start(rows, 0, delay); else lift.place(rows, 0);
    }

    private static final Map<ViewGroup, Lift> LIFTS = new WeakHashMap<>();

    /** Draws every row of a list a little lower than it is, by less and less. */
    private static final class Lift {
        private ValueAnimator way;
        private float left;
        /** A row that stands still, or null. */
        private View there;
        /** What was moved, also a row the list has let go of since. */
        private final Set<View> moved = new HashSet<>();

        void start(ViewGroup rows, float by, int delay) {
            if (way != null) way.cancel();
            float from = left + by;
            way = ValueAnimator.ofFloat(from, 0).setDuration(ROW_MS);
            way.setInterpolator(ENTER);
            way.setStartDelay(delay);
            way.addUpdateListener(at -> place(rows, (Float) at.getAnimatedValue()));
            way.start();
            place(rows, from);
        }

        private void place(ViewGroup rows, float by) {
            left = by;
            Set<View> now = new HashSet<>();
            for (int i = 0; i < rows.getChildCount(); i++) {
                View row = rows.getChildAt(i);
                row.setTranslationY(row == there ? 0 : by);
                now.add(row);
            }
            for (View row : moved) if (!now.contains(row)) row.setTranslationY(0);
            moved.clear();
            if (by != 0) moved.addAll(now);
        }
    }

    /** Rows of the chat list that stand elsewhere now glide there from {@code by} pixels away; null is a new one. */
    static void reorder(Map<View, Integer> rows) {
        if (!allowed()) return;
        for (Map.Entry<View, Integer> one : rows.entrySet()) {
            View row = one.getKey();
            if (one.getValue() == null) row.setAlpha(0);
            else row.setTranslationY(one.getValue());
            row.animate().alpha(1).translationY(0).setDuration(ROW_MS).setInterpolator(SETTLE).withEndAction(() -> {
                row.setAlpha(1);
                row.setTranslationY(0);
            });
        }
    }

    /** Something small that was not there, or says something else now: a count, a key, a badge. */
    static void pop(View view) {
        if (!allowed() || !view.isLaidOut()) return;
        view.setScaleX(0.6f);
        view.setScaleY(0.6f);
        view.animate().scaleX(1).scaleY(1).setDuration(POP_MS).setInterpolator(ENTER).withEndAction(() -> {
            view.setScaleX(1);
            view.setScaleY(1);
        });
    }

    /** A strip that opens over the message box, or a page of the panel under it. */
    static void appear(View view) {
        if (!allowed()) return;
        view.setAlpha(0);
        view.setTranslationY(8 * view.getResources().getDisplayMetrics().density);
        view.animate().alpha(1).translationY(0).setDuration(POP_MS).setInterpolator(ENTER).withEndAction(() -> {
            view.setAlpha(1);
            view.setTranslationY(0);
        });
    }

    /** Has a key give a little under the finger. The system plays it, and skips it where animations are off. */
    static void gives(View key) {
        if (key.getStateListAnimator() != null) return;
        StateListAnimator states = new StateListAnimator();
        states.addState(new int[]{android.R.attr.state_pressed}, scale(key, 0.88f, PRESS_MS));
        states.addState(new int[0], scale(key, 1, POP_MS));
        key.setStateListAnimator(states);
    }

    private static ObjectAnimator scale(View key, float to, int time) {
        ObjectAnimator scale = ObjectAnimator.ofPropertyValuesHolder(key,
                PropertyValuesHolder.ofFloat(View.SCALE_X, to), PropertyValuesHolder.ofFloat(View.SCALE_Y, to)).setDuration(time);
        scale.setInterpolator(ENTER);
        return scale;
    }

    /** Takes {@code gone} out of {@code parent}, which can be used at once, and lets its picture fade. */
    static void fadeOut(ViewGroup parent, View gone) {
        parent.removeView(gone);
        if (!allowed() || !parent.isAttachedToWindow() || gone.getWidth() == 0) return;
        parent.getOverlay().add(gone);
        gone.animate().alpha(0).setDuration(PRESS_MS).setInterpolator(LEAVE)
                .withEndAction(() -> parent.getOverlay().remove(gone));
    }

    /** A chat's preview: the card grows a little as it comes, and the menu under it settles into its place. */
    static void preview(View shade, View card, View menu) {
        if (!allowed()) return;
        shade.setAlpha(0);
        shade.animate().alpha(1).setDuration(SHEET_MS);
        card.setAlpha(0);
        card.setScaleX(0.92f);
        card.setScaleY(0.92f);
        card.animate().alpha(1).scaleX(1).scaleY(1).setDuration(SHEET_MS).setInterpolator(SETTLE);
        menu.setAlpha(0);
        menu.setTranslationY(-24 * shade.getResources().getDisplayMetrics().density);
        menu.animate().alpha(1).translationY(0).setDuration(SHEET_MS).setInterpolator(SETTLE);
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
