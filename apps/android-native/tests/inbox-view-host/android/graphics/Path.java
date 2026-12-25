package android.graphics;

public class Path {
    public enum Direction { CW, CCW }
    public void moveTo(float x, float y) {}
    public void lineTo(float x, float y) {}
    public void quadTo(float x1, float y1, float x2, float y2) {}
    public void close() {}
    public void cubicTo(float x1, float y1, float x2, float y2, float x3, float y3) {}
    public void addCircle(float x, float y, float radius, Direction direction) {}
    /** How many were made and built, for the tests of what drawing costs. */
    public static int madeForTest, builtForTest;
    public float offsetForTest;
    public Path() { madeForTest++; }
    public void reset() {}
    public void offset(float dx, float dy, Path into) { into.offsetForTest = dy; }
    public void addRoundRect(float l, float t, float r, float b, float[] radii, Direction direction) { builtForTest++; }
    public void addRoundRect(float l, float t, float r, float b, float rx, float ry, Direction direction) {}
}
