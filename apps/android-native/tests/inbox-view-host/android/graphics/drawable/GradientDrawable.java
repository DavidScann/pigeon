package android.graphics.drawable;

public class GradientDrawable extends Drawable {
    public static final int OVAL = 1;
    public void setShape(int value) {}
    private int fill, strokeWidth, strokeColor;
    public GradientDrawable() { super(0, 0); }
    public void setColor(int value) { fill = value; }
    public void setCornerRadius(float radius) {}
    public void setCornerRadii(float[] radii) {}
    public void setStroke(int width, int color) { strokeWidth = width; strokeColor = color; }
    public int fillForTest() { return fill; }
    public int strokeWidthForTest() { return strokeWidth; }
    public int strokeColorForTest() { return strokeColor; }
}
