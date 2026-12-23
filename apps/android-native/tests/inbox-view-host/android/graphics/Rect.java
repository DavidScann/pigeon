package android.graphics;

public class Rect {
    public int left, top, right, bottom;
    public void set(int l, int t, int r, int b) { left = l; top = t; right = r; bottom = b; }
    public void set(Rect other) { set(other.left, other.top, other.right, other.bottom); }
    @Override public boolean equals(Object value) {
        if (!(value instanceof Rect)) return false;
        Rect other = (Rect) value;
        return left == other.left && top == other.top && right == other.right && bottom == other.bottom;
    }
    @Override public int hashCode() { return left + 31 * top + 961 * right + 29791 * bottom; }
    public int width() { return right - left; }
    public int height() { return bottom - top; }
    public float exactCenterX() { return (left + right) / 2f; }
    public float exactCenterY() { return (top + bottom) / 2f; }
}
