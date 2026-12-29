package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Outline;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewOutlineProvider;
import android.view.animation.DecelerateInterpolator;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.ScrollView;
import android.widget.TextView;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/** The people in the call of a group, a tile for each. The tiles fill the screen, and very many are scrolled through. */
final class CallGrid extends ScrollView {
    private static final int GAP_DP = 8, LEAST_DP = 112, CORNER_DP = 20, MOVE_MS = 200;

    private final Board board;
    private final Map<String, Tile> shown = new HashMap<>();
    private int room;

    CallGrid(Context context) {
        super(context);
        setVerticalScrollBarEnabled(false);
        // That there are more is seen at the edge.
        setVerticalFadingEdgeEnabled(true);
        setFadingEdgeLength(dp(24));
        board = new Board(context);
        addView(board, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
    }

    /** Who stays keeps their tile, and what a screen reader is on. */
    void show(List<CallParty.Guest> guests, Map<String, Bitmap> faces) {
        Set<String> here = new HashSet<>();
        for (CallParty.Guest guest : guests) here.add(guest.id);
        boolean moved = false;
        for (java.util.Iterator<Map.Entry<String, Tile>> each = shown.entrySet().iterator(); each.hasNext(); ) {
            Map.Entry<String, Tile> one = each.next();
            if (here.contains(one.getKey())) continue;
            board.removeView(one.getValue());
            each.remove();
            moved = true;
        }
        for (int i = 0; i < guests.size(); i++) {
            CallParty.Guest guest = guests.get(i);
            Tile tile = shown.get(guest.id);
            if (tile == null) shown.put(guest.id, tile = new Tile(getContext()));
            if (board.getChildAt(i) != tile) {
                if (tile.getParent() != null) board.removeView(tile);
                board.addView(tile, i);
                moved = true;
            }
            tile.show(guest, faces.get(guest.id));
        }
        if (moved) board.move();
    }

    @Override protected void onMeasure(int width, int height) {
        room = MeasureSpec.getSize(height);
        super.onMeasure(width, height);
    }

    /** Holds the tiles and has them glide to their places when someone comes or goes. */
    private final class Board extends ViewGroup {
        private int[] goals = {};
        private ValueAnimator glide;
        private float gone = 1;

        Board(Context context) { super(context); }

        void move() {
            if (glide != null) glide.cancel();
            for (int i = 0; i < getChildCount(); i++) {
                Tile tile = (Tile) getChildAt(i);
                tile.from = tile.getWidth() == 0 ? null : new int[]{tile.getLeft(), tile.getTop(), tile.getRight(), tile.getBottom()};
                if (tile.from == null) { tile.setAlpha(0); tile.animate().alpha(1).setDuration(MOVE_MS); }
            }
            gone = 0;
            glide = ValueAnimator.ofFloat(0, 1).setDuration(MOVE_MS);
            glide.setInterpolator(new DecelerateInterpolator());
            glide.addUpdateListener(now -> { gone = (float) now.getAnimatedValue(); place(); });
            requestLayout();
            glide.start();
        }

        @Override protected void onMeasure(int width, int height) {
            int wide = MeasureSpec.getSize(width);
            float words = Math.max(1, Math.min(1.5f, getResources().getConfiguration().fontScale));
            TileMath all = TileMath.lay(getChildCount(), wide, room, dp(GAP_DP), Math.round(dp(LEAST_DP) * words));
            goals = all.edges;
            for (int i = 0; i < getChildCount(); i++) size(getChildAt(i), goals[4 * i + 2] - goals[4 * i], goals[4 * i + 3] - goals[4 * i + 1]);
            setMeasuredDimension(wide, all.height);
        }

        @Override protected void onLayout(boolean changed, int left, int top, int right, int bottom) { place(); }

        private void place() {
            for (int i = 0; i < getChildCount() && 4 * i + 3 < goals.length; i++) {
                Tile tile = (Tile) getChildAt(i);
                int[] at = new int[4];
                for (int edge = 0; edge < 4; edge++) {
                    int goal = goals[4 * i + edge];
                    at[edge] = tile.from == null ? goal : Math.round(tile.from[edge] + (goal - tile.from[edge]) * gone);
                }
                size(tile, at[2] - at[0], at[3] - at[1]);
                tile.layout(at[0], at[1], at[2], at[3]);
            }
        }

        private void size(View tile, int width, int height) {
            tile.measure(MeasureSpec.makeMeasureSpec(width, MeasureSpec.EXACTLY), MeasureSpec.makeMeasureSpec(height, MeasureSpec.EXACTLY));
        }

        @Override protected void onDetachedFromWindow() {
            super.onDetachedFromWindow();
            if (glide != null) glide.end();
        }
    }

    /** One person: their picture in the middle, their name in the corner. */
    private final class Tile extends FrameLayout {
        private final ImageView face;
        private final TextView name, state;
        private final GradientDrawable ground = new GradientDrawable();
        private Bitmap picture;
        private String letter;
        /** Where it was when the tiles began to move, or null when it is new. */
        int[] from;

        Tile(Context context) {
            super(context);
            ground.setCornerRadius(dp(CORNER_DP));
            setBackground(ground);
            setFocusable(true); // Read out as one.
            face = new ImageView(context);
            face.setScaleType(ImageView.ScaleType.CENTER_CROP);
            face.setOutlineProvider(new ViewOutlineProvider() {
                @Override public void getOutline(View view, Outline outline) { outline.setOval(0, 0, view.getWidth(), view.getHeight()); }
            });
            face.setClipToOutline(true);
            addView(face, new LayoutParams(0, 0, Gravity.CENTER_HORIZONTAL | Gravity.TOP));
            android.widget.LinearLayout words = new android.widget.LinearLayout(context);
            words.setOrientation(android.widget.LinearLayout.VERTICAL);
            words.setPadding(dp(12), 0, dp(12), dp(8));
            name = line(context, 14);
            name.setCompoundDrawablePadding(dp(4));
            words.addView(name);
            state = line(context, 12);
            state.setText(CallParty.RINGS);
            words.addView(state);
            addView(words, new LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT, Gravity.BOTTOM | Gravity.START));
        }

        private TextView line(Context context, int size) {
            TextView line = new TextView(context);
            line.setTextSize(size);
            line.setTextColor(0xffffffff);
            line.setSingleLine();
            line.setEllipsize(android.text.TextUtils.TruncateAt.END);
            line.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
            return line;
        }

        /** @param theirs their picture, or null for their initial */
        void show(CallParty.Guest guest, Bitmap theirs) {
            String first = guest.id.isEmpty() ? "+" + guest.more : NativeInboxAdapter.initial(guest.name);
            if (letter == null || picture != theirs || !letter.equals(first)) {
                picture = theirs;
                letter = first;
                int color = guest.id.isEmpty() ? 0xff5c6066 : NativeInboxAdapter.avatarColor(guest.id);
                if (theirs != null) { face.setImageBitmap(theirs); color = Bitmap.createScaledBitmap(theirs, 1, 1, true).getPixel(0, 0); }
                else face.setImageDrawable(new InitialDrawable(color, first));
                ground.setColor(deep(color));
            }
            if (!guest.name.contentEquals(name.getText())) name.setText(guest.name);
            if (guest.muted != (name.getCompoundDrawablesRelative()[0] != null)) {
                android.graphics.drawable.Drawable mark = guest.muted ? ChatHeaderIcon.drawable(ChatHeaderIcon.Icon.MIC_OFF, 0xffffffff) : null;
                if (mark != null) mark.setBounds(0, 0, dp(20), dp(20));
                name.setCompoundDrawablesRelative(mark, null, null, null);
            }
            // Paler until they are in it.
            state.setVisibility(guest.ringing && !guest.id.isEmpty() ? VISIBLE : GONE);
            face.setAlpha(guest.ringing ? 0.5f : 1);
            ground.setAlpha(guest.ringing ? 0x80 : 0xff);
            setContentDescription(guest.id.isEmpty() ? guest.name : guest.ringing ? guest.name + ", ringing" : guest.muted ? guest.name + ", muted" : guest.name);
        }

        /** The picture has what the words leave free. */
        @Override protected void onMeasure(int width, int height) {
            int wide = MeasureSpec.getSize(width), high = MeasureSpec.getSize(height);
            View words = getChildAt(1);
            words.measure(MeasureSpec.makeMeasureSpec(wide, MeasureSpec.AT_MOST), MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED));
            int free = high - words.getMeasuredHeight();
            int side = Math.max(dp(32), Math.min(dp(136), Math.min(Math.round(wide * 0.5f), Math.min(free - dp(16), Math.round(high * 0.55f)))));
            LayoutParams at = (LayoutParams) face.getLayoutParams();
            at.width = at.height = side;
            // In the middle of the tile where there is room for that, else of what is free.
            at.topMargin = Math.max(0, Math.min((high - side) / 2, free - dp(4) - side));
            super.onMeasure(width, height);
        }
    }

    /** So dark that white is read on it. */
    private static int deep(int color) {
        int all = 0xff;
        for (int shift = 16; shift >= 0; shift -= 8) all = all << 8 | Math.round(0x16 + (color >> shift & 0xff) * 0.32f);
        return all;
    }

    private int dp(int value) { return Math.round(value * getResources().getDisplayMetrics().density); }
}
