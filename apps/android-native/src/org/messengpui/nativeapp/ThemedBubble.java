package org.messengpui.nativeapp;

import android.graphics.Canvas;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.Rect;
import android.graphics.Shader;
import android.graphics.drawable.GradientDrawable;
import android.view.View;
import android.view.ViewParent;
import android.widget.AbsListView;
import java.util.Arrays;

/**
 * A message bubble that can show a theme's gradient as one sheet behind the whole conversation: each
 * bubble is a window onto it, so its colors change as it moves up the screen.
 *
 * <p>One {@link Shade} holds the only paint and shader of a side. A bubble draws its own outline moved down
 * to where it stands, on a canvas moved up by as much: the shader stays where it was built and nothing is
 * made while drawing. A bubble that moved is drawn again ({@link #follow}).
 *
 * <p>Without a shade this is a {@link GradientDrawable}, drawing exactly as before.
 */
final class ThemedBubble extends GradientDrawable {
    /** One side's paint. Its shader is rebuilt only when the colors or the height change. */
    static final class Shade {
        final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private int[] colors;
        private int span;

        /** {@code span} is how far down the gradient reaches: the screen's height. */
        void set(int[] next, int height) {
            if (height == span && Arrays.equals(next, colors)) return;
            colors = next.clone();
            span = height;
            paint.setColor(colors[0]);
            paint.setShader(colors.length < 2 ? null
                    : new LinearGradient(0, 0, 0, Math.max(1, height), colors, null, Shader.TileMode.CLAMP));
        }
    }

    private final float[] corners = new float[8];
    /** The outline where the bubble is, and the same moved to where it stands on the screen. */
    private final Path outline = new Path(), placed = new Path();
    private final Rect outlined = new Rect();
    private boolean stale = true;
    private Shade shade;
    private int drawnAt;

    /** Draws this sheet, or goes back to drawing as usual for null. Set after the usual color. */
    void shade(Shade next) {
        shade = next;
        // The usual drawing is left for the ring around a reply.
        if (next != null) setColor(0);
        invalidateSelf();
    }

    Shade shade() { return shade; }

    @Override public void setCornerRadius(float radius) {
        Arrays.fill(corners, radius);
        stale = true;
        super.setCornerRadius(radius);
    }

    @Override public void setCornerRadii(float[] radii) {
        if (radii == null) Arrays.fill(corners, 0);
        else System.arraycopy(radii, 0, corners, 0, corners.length);
        stale = true;
        super.setCornerRadii(radii);
    }

    @Override public void draw(Canvas canvas) {
        if (shade != null) {
            Rect bounds = getBounds();
            if (stale || !outlined.equals(bounds)) {
                outlined.set(bounds);
                outline.reset();
                outline.addRoundRect(bounds.left, bounds.top, bounds.right, bounds.bottom, corners,
                        Path.Direction.CW);
                stale = false;
            }
            drawnAt = position();
            outline.offset(0, drawnAt, placed);
            canvas.save();
            canvas.translate(0, -drawnAt);
            canvas.drawPath(placed, shade.paint);
            canvas.restore();
        }
        super.draw(canvas);
    }

    /** Draws again if the bubble is no longer where it was drawn. Makes nothing. */
    void follow() {
        if (shade != null && position() != drawnAt) invalidateSelf();
    }

    /** How far below the list's top the view that wears this bubble stands. */
    private int position() {
        Object owner = getCallback();
        if (!(owner instanceof View)) return drawnAt;
        View view = (View) owner;
        int y = 0;
        while (true) {
            y += view.getTop() + Math.round(view.getTranslationY());
            ViewParent parent = view.getParent();
            if (!(parent instanceof View) || parent instanceof AbsListView) return y;
            view = (View) parent;
            y -= view.getScrollY();
        }
    }
}
