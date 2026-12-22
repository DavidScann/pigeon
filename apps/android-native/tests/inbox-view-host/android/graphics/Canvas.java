package android.graphics;

/** Host double: remembers what was drawn. */
public class Canvas {
    public final StringBuilder drawn = new StringBuilder();
    public void drawCircle(float x, float y, float radius, Paint paint) {
        drawn.append("circle ").append(Integer.toHexString(paint.getColor())).append(' ').append(radius).append(';');
    }
    public void drawText(String text, float x, float y, Paint paint) {
        drawn.append("text ").append(text).append(' ').append(Integer.toHexString(paint.getColor())).append(';');
    }
}
