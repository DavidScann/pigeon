package android.graphics;

public class Paint {
    public static final int ANTI_ALIAS_FLAG = 1;
    public enum Align { LEFT, CENTER, RIGHT }
    private int color;
    public Paint(int flags) {}
    public void setTextAlign(Align value) {}
    public void setColor(int value) { color = value; }
    public int getColor() { return color; }
    public void setTextSize(float value) {}
    public float ascent() { return -10; }
    public float descent() { return 2; }
    public void setAlpha(int value) {}
    public ColorFilter setColorFilter(ColorFilter filter) { return filter; }
}
