package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;
import android.os.SystemClock;
import android.view.Gravity;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;

/**
 * One option of a poll: the words with the pictures of some who voted for it and their number, and under them a thin bar that is
 * filled by the part of the voters who chose it. Used in plain and in encrypted chats.
 */
final class PollChoice extends LinearLayout {
    /** Draws the round picture of a person over their initial. A null ID lets go of it. */
    interface Faces {
        void show(TextView view, String id, String name, String thread);
    }

    static final int FACES = 3;
    private static final int FACE_DP = 20, PRESSED_DP = 48;

    /** The pictures, the first voter first. */
    final TextView[] faces;
    /** The pictures and the number together; pressed to see who voted. */
    final LinearLayout who;
    final Bar bar;
    private final Faces painter;

    /**
     * {@code share} and {@code from}, what it was before, are out of 1000. {@code accent} is the color of the chat, and
     * {@code picked} is whether the mark is set, or null where one does not vote.
     */
    PollChoice(Context context, Palette palette, Polls.Choice choice, int share, int from, Boolean picked, String thread,
            Faces painter, int accent) {
        super(context);
        this.painter = painter;
        setOrientation(VERTICAL);
        LinearLayout top = new LinearLayout(context);
        top.setGravity(Gravity.CENTER_VERTICAL);
        // A minimum, not a height: large text makes the row taller.
        if (picked != null) top.setMinimumHeight(dp(PRESSED_DP));
        if (picked != null) {
            View mark = new View(context);
            mark.setBackground(new Mark(picked, picked ? accent : palette.subtle, palette.inkOn(accent), dp(2)));
            LayoutParams place = new LayoutParams(dp(20), dp(20));
            place.setMarginEnd(dp(12));
            place.bottomMargin = dp(8);
            top.addView(mark, place);
        }
        LayoutParams middle = new LayoutParams(0, -2, 1);
        if (picked != null) {
            middle.topMargin = dp(6);
            middle.bottomMargin = dp(14);
        }
        top.addView(PollCard.text(context, choice.text, picked == null ? 15 : 16, palette.ink), middle);

        who = new LinearLayout(context);
        who.setGravity(Gravity.CENTER_VERTICAL);
        who.setPaddingRelative(dp(12), 0, 0, picked == null ? 0 : dp(16));
        faces = new TextView[painter == null ? 0 : Math.min(FACES, choice.voterIds.size())];
        for (int i = 0; i < faces.length; i++) {
            TextView face = face(context, 9);
            LayoutParams place = new LayoutParams(dp(FACE_DP), dp(FACE_DP));
            if (i > 0) place.setMarginStart(-dp(6));
            who.addView(face, place);
            painter.show(face, choice.voterIds.get(i), choice.voters.get(i), thread);
            faces[i] = face;
        }
        TextView count = PollCard.text(context, choice.votes == 0 ? "" : String.valueOf(choice.votes), 13, palette.secondary);
        LayoutParams last = new LayoutParams(-2, -2);
        if (faces.length > 0) last.setMarginStart(dp(6));
        who.addView(count, last);
        top.addView(who, new LayoutParams(-2, -2));
        addView(top, new LayoutParams(-1, -2));

        bar = new Bar(faint(palette.ink), palette.dark ? lighter(accent) : accent, from, share);
        View rail = new View(context);
        rail.setBackground(bar);
        LayoutParams under = new LayoutParams(-1, dp(4));
        if (picked != null) under.setMarginStart(dp(32));
        // Close to its words, in the free part of the height that is there for the finger.
        under.topMargin = dp(picked == null ? 6 : -8);
        under.bottomMargin = dp(picked == null ? 0 : 8);
        addView(rail, under);
        setContentDescription(choice.text + ", " + Polls.count(choice.votes) + (choice.mine ? ", your vote" : ""));
    }

    /** A small circle for a person's picture, with their initial in the middle. */
    static TextView face(Context context, int size) {
        TextView face = PollCard.text(context, "", size, 0xffffffff);
        face.setTextAlignment(TEXT_ALIGNMENT_GRAVITY);
        face.setIncludeFontPadding(false);
        face.setGravity(Gravity.CENTER);
        face.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        return face;
    }

    private int dp(int n) { return Math.round(getResources().getDisplayMetrics().density * n); }

    /** Offers the list of who voted. */
    void asks(Polls.Choice choice, Runnable asked) {
        if (asked == null || choice.voters.isEmpty()) return;
        who.setContentDescription("Show who voted for " + choice.text + ", " + Polls.count(choice.votes));
        who.setMinimumHeight(dp(PRESSED_DP));
        who.setMinimumWidth(dp(PRESSED_DP));
        who.setGravity(Gravity.CENTER_VERTICAL | Gravity.END);
        who.setFocusable(true);
        who.setOnClickListener(view -> asked.run());
    }

    /** The row is taken away: the pictures need not be loaded for it. */
    void release() {
        for (TextView face : faces) painter.show(face, null, null, null);
    }

    /** A color that is hardly seen, on the card and on the screen alike. */
    static int faint(int color) { return color & 0xffffff | 0x24000000; }

    /** The color of the chat with some white in it, so that a thin bar is seen on a dark card. */
    static int lighter(int color) {
        int out = 0xff;
        for (int shift = 16; shift >= 0; shift -= 8) {
            int from = color >> shift & 0xff;
            out = out << 8 | Math.round(from + (255 - from) * 0.35f);
        }
        return out;
    }

    /** The bar under an option. */
    static final class Bar extends Drawable {
        private static final long GROWS_MS = 240;
        /** Out of 1000. */
        final int share;
        private final int from, ground, fill;
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private long began;

        Bar(int ground, int fill, int from, int share) {
            this.ground = ground;
            this.fill = fill;
            this.from = ValueAnimator.areAnimatorsEnabled() ? from : share;
            this.share = share;
        }

        @Override public void draw(Canvas canvas) {
            Rect box = getBounds();
            float round = box.height() / 2f;
            paint.setColor(ground);
            canvas.drawRoundRect(box.left, box.top, box.right, box.bottom, round, round, paint);
            float now = share;
            if (from != share) {
                long time = SystemClock.uptimeMillis();
                if (began == 0) began = time;
                float left = 1 - Math.min(1f, (time - began) / (float) GROWS_MS);
                now = share + (from - share) * left * left * left;
                if (left > 0) invalidateSelf();
            }
            if (now <= 0) return;
            float wide = Math.max(2 * round, box.width() * now / 1000f);
            boolean mirrored = getLayoutDirection() == View.LAYOUT_DIRECTION_RTL;
            paint.setColor(fill);
            canvas.drawRoundRect(mirrored ? box.right - wide : box.left, box.top,
                    mirrored ? box.right : box.left + wide, box.bottom, round, round, paint);
        }

        @Override public void setAlpha(int value) {}
        @Override public void setColorFilter(ColorFilter filter) {}
        @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }

    /** The mark: a rounded square, as several can be set, or a filled one with a tick. */
    private static final class Mark extends Drawable {
        private final boolean on;
        private final int color, tick, line;
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path path = new Path();

        Mark(boolean on, int color, int tick, int line) {
            this.on = on;
            this.color = color;
            this.tick = tick;
            this.line = line;
        }

        @Override public void draw(Canvas canvas) {
            Rect box = getBounds();
            float size = box.width();
            paint.setColor(color);
            paint.setStrokeWidth(line);
            paint.setStyle(on ? Paint.Style.FILL : Paint.Style.STROKE);
            float in = on ? 0 : line / 2f, round = size * 0.28f;
            canvas.drawRoundRect(box.left + in, box.top + in, box.right - in, box.bottom - in, round, round, paint);
            if (!on) return;
            path.reset();
            path.moveTo(box.left + size * 0.29f, box.top + size * 0.52f);
            path.lineTo(box.left + size * 0.44f, box.top + size * 0.67f);
            path.lineTo(box.left + size * 0.72f, box.top + size * 0.36f);
            paint.setColor(tick);
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeCap(Paint.Cap.ROUND);
            canvas.drawPath(path, paint);
        }

        @Override public void setAlpha(int value) {}
        @Override public void setColorFilter(ColorFilter filter) {}
        @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }
}
