package android.graphics;

public class Path {
    public enum Direction { CW, CCW }
    public void moveTo(float x, float y) {}
    public void lineTo(float x, float y) {}
    public void quadTo(float x1, float y1, float x2, float y2) {}
    public void close() {}
    public void reset() {}
    public void addRoundRect(float l, float t, float r, float b, float rx, float ry, Direction direction) {}
}
