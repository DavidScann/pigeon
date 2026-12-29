package android.graphics.drawable;

import android.graphics.Canvas;
import android.graphics.Rect;

public class Drawable {
    public interface Callback {}
    private Callback callback;
    public void setCallback(Callback value) { callback = value; }
    public Callback getCallback() { return callback; }
    private int invalidations;
    public int invalidationsForTest() { return invalidations; }
    public final int color, radius;
    private final Rect bounds = new Rect();
    public Drawable() { this(0, 0); }
    public Drawable(int color, int radius) { this.color = color; this.radius = radius; }
    public void setBounds(int left, int top, int right, int bottom) { bounds.set(left, top, right, bottom); }
    public Rect getBounds() { return bounds; }
    public void draw(Canvas canvas) {}
    public boolean getPadding(Rect padding) { return false; }
    public void setAlpha(int value) {}
    public void setColorFilter(android.graphics.ColorFilter filter) {}
    public int getOpacity() { return 0; }
    public int getLayoutDirection() { return 0; }
    public void invalidateSelf() { invalidations++; }
    public int getIntrinsicWidth() { return -1; }
    public int getIntrinsicHeight() { return -1; }
    private int level;
    public final boolean setLevel(int value) {
        if (value == level) return false;
        level = value;
        return onLevelChange(value);
    }
    public final int getLevel() { return level; }
    protected boolean onLevelChange(int value) { return false; }
}
