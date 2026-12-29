package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;
import android.view.Gravity;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;

/**
 * One option of a poll: a rounded bar that is filled as far as the option is ahead, with the mark, the words, the
 * pictures of some who voted for it and their number. Used in plain and in encrypted chats.
 */
final class PollChoice extends LinearLayout {
    /** Draws the round picture of a person over their initial. A null ID lets go of it. */
    interface Faces {
        void show(TextView view, String id, String name, String thread);
    }

    static final int FACES = 3;
    private static final int FACE_DP = 20, HEIGHT_DP = 48;

    /** The pictures, the first voter first. */
    final TextView[] faces;
    /** The pictures and the number together; pressed to see who voted. */
    final LinearLayout who;
    private final Faces painter;

    /** {@code picked} is whether the mark is set, or null where nobody can vote. */
    PollChoice(Context context, Palette palette, Polls.Choice choice, int most, Boolean picked, String thread,
            Faces painter) {
        super(context);
        this.painter = painter;
        setGravity(Gravity.CENTER_VERTICAL);
        // A minimum, not a height: large text makes the row taller.
        setMinimumHeight(dp(HEIGHT_DP));
        setBackground(new Bar(dp(12), over(palette, palette.ink, 0.08f),
                over(palette, palette.linkStrong, palette.dark ? 0.38f : 0.24f), Polls.share(choice.votes, most)));
        boolean on = picked == null ? choice.mine : picked;
        int start = dp(12);
        if (picked != null || choice.mine) {
            View mark = new View(context);
            mark.setBackground(new Mark(on, on ? palette.linkStrong : palette.subtle, palette.inkOn(palette.linkStrong), dp(2)));
            LayoutParams place = new LayoutParams(dp(20), dp(20));
            place.setMarginStart(dp(12));
            addView(mark, place);
            start = dp(10);
        }
        TextView words = text(context, choice.text, 15, palette.ink);
        LayoutParams middle = new LayoutParams(0, -2, 1);
        middle.setMarginStart(start);
        middle.topMargin = middle.bottomMargin = dp(8);
        addView(words, middle);

        who = new LinearLayout(context);
        who.setGravity(Gravity.CENTER_VERTICAL);
        who.setMinimumHeight(dp(HEIGHT_DP));
        who.setPaddingRelative(dp(8), 0, dp(12), 0);
        faces = new TextView[painter == null ? 0 : Math.min(FACES, choice.voterIds.size())];
        for (int i = 0; i < faces.length; i++) {
            TextView face = text(context, "", 9, 0xffffffff);
            face.setTextAlignment(TEXT_ALIGNMENT_GRAVITY);
            face.setIncludeFontPadding(false);
            face.setGravity(Gravity.CENTER);
            face.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
            LayoutParams place = new LayoutParams(dp(FACE_DP), dp(FACE_DP));
            if (i > 0) place.setMarginStart(-dp(6));
            who.addView(face, place);
            painter.show(face, choice.voterIds.get(i), choice.voters.get(i), thread);
            faces[i] = face;
        }
        TextView count = text(context, choice.votes == 0 ? "" : String.valueOf(choice.votes), 13, palette.secondary);
        LayoutParams last = new LayoutParams(-2, -2);
        if (faces.length > 0) last.setMarginStart(dp(6));
        who.addView(count, last);
        addView(who, new LayoutParams(-2, -2));
        setContentDescription(choice.text + ", " + Polls.count(choice.votes) + (choice.mine ? ", your vote" : ""));
    }

    private int dp(int n) { return Math.round(getResources().getDisplayMetrics().density * n); }

    private static TextView text(Context context, String value, int size, int color) {
        TextView view = new TextView(context);
        // By the screen's direction, not by the language of the words.
        view.setTextAlignment(TEXT_ALIGNMENT_VIEW_START);
        view.setText(value);
        view.setTextSize(size);
        view.setTextColor(color);
        return view;
    }

    /** Offers the list of who voted. */
    void asks(Polls.Choice choice, Runnable asked) {
        if (asked == null || choice.voters.isEmpty()) return;
        who.setContentDescription("Show who voted for " + choice.text + ", " + Polls.count(choice.votes));
        who.setFocusable(true);
        who.setOnClickListener(view -> asked.run());
    }

    /** The row is taken away: the pictures need not be loaded for it. */
    void release() {
        for (TextView face : faces) painter.show(face, null, null, null);
    }

    /** A color of the card with some of another in it. */
    static int over(Palette palette, int color, float part) {
        int out = 0xff;
        for (int shift = 16; shift >= 0; shift -= 8) {
            int from = palette.incoming >> shift & 0xff, to = color >> shift & 0xff;
            out = out << 8 | Math.round(from + (to - from) * part);
        }
        return out;
    }

    /** The bar behind an option. */
    static final class Bar extends Drawable {
        final int share;
        private final int radius, ground, fill;
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path shape = new Path();

        /** {@code share} is out of 1000. */
        Bar(int radius, int ground, int fill, int share) {
            this.radius = radius;
            this.ground = ground;
            this.fill = fill;
            this.share = share;
        }

        @Override public void draw(Canvas canvas) {
            Rect box = getBounds();
            paint.setColor(ground);
            canvas.drawRoundRect(box.left, box.top, box.right, box.bottom, radius, radius, paint);
            if (share <= 0) return;
            boolean mirrored = getLayoutDirection() == View.LAYOUT_DIRECTION_RTL;
            float wide = Math.max(2f * radius, box.width() * share / 1000f);
            shape.reset();
            shape.addRoundRect(mirrored ? box.right - wide : box.left, box.top,
                    mirrored ? box.right : box.left + wide, box.bottom, radius, radius, Path.Direction.CW);
            paint.setColor(fill);
            canvas.drawPath(shape, paint);
        }

        @Override public void setAlpha(int value) {}
        @Override public void setColorFilter(ColorFilter filter) {}
        @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }

    /** The round mark: a ring, or a filled one with a tick. */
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
            float size = box.width(), x = box.left + size / 2, y = box.top + size / 2;
            paint.setColor(color);
            paint.setStrokeWidth(line);
            paint.setStyle(on ? Paint.Style.FILL : Paint.Style.STROKE);
            canvas.drawCircle(x, y, on ? size / 2 : (size - line) / 2, paint);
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
