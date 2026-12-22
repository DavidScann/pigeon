package android.graphics.drawable;

import android.graphics.Canvas;
import android.graphics.Rect;

public class Drawable {
    public final int color, radius;
    private final Rect bounds = new Rect();
    public Drawable() { this(0, 0); }
    public Drawable(int color, int radius) { this.color = color; this.radius = radius; }
    public void setBounds(int left, int top, int right, int bottom) { bounds.set(left, top, right, bottom); }
    public Rect getBounds() { return bounds; }
    public void draw(Canvas canvas) {}
    public void setAlpha(int value) {}
    public void setColorFilter(android.graphics.ColorFilter filter) {}
    public int getOpacity() { return 0; }
    public void invalidateSelf() {}
}
