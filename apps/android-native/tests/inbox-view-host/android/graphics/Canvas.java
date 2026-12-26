package android.graphics;

/** Host double: remembers what was drawn. */
public class Canvas {
    public final StringBuilder drawn = new StringBuilder();
    private int saves;
    public int save() { return saves++; }
    public void restoreToCount(int count) { saves = count; }
    public void restore() { saves--; }
    public void translate(float x, float y) { shiftedForTest = y; drawn.append("translate ").append((int) x).append(',').append((int) y).append(';'); }
    public void scale(float x, float y) {}
    public void scale(float x, float y, float px, float py) { if (x < 0) drawn.append("mirror;"); }
    public void rotate(float degrees, float px, float py) {}
    public boolean clipPath(Path path) { drawn.append("clip;"); return true; }
    public void drawArc(float l, float t, float r, float b, float start, float sweep, boolean wedge, Paint paint) {
        drawn.append("arc ").append(Math.round(sweep)).append(";");
    }
    public void drawLine(float x1, float y1, float x2, float y2, Paint paint) {
        drawn.append("line ").append(Integer.toHexString(paint.getColor())).append(';');
    }
    public void drawRoundRect(float l, float t, float r, float b, float rx, float ry, Paint paint) {}
    public Paint pathPaintForTest;
    public Path pathForTest;
    public int pathsForTest;
    public float shiftedForTest;
    public void drawPath(Path path, Paint paint) {
        pathsForTest++;
        pathForTest = path;
        pathPaintForTest = paint;
    }
    public void drawCircle(float x, float y, float radius, Paint paint) {
        drawn.append("circle ").append(Integer.toHexString(paint.getColor())).append(' ').append(radius).append(';');
    }
    public void drawText(String text, float x, float y, Paint paint) {
        drawn.append("text ").append(text).append(' ').append(Integer.toHexString(paint.getColor())).append(';');
    }
}
