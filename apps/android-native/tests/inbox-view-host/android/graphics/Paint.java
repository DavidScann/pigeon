package android.graphics;

public class Paint {
    public static final int ANTI_ALIAS_FLAG = 1;
    public enum Align { LEFT, CENTER, RIGHT }
    public enum Style { FILL, STROKE, FILL_AND_STROKE }
    public enum Cap { ROUND }
    public enum Join { ROUND }
    public void setStyle(Style value) {}
    public void setStrokeCap(Cap value) {}
    public void setStrokeJoin(Join value) {}
    public void setStrokeWidth(float value) {}
    private int color;
    private Shader shader;
    public static int madeForTest;
    public Paint(int flags) { madeForTest++; }
    public Shader setShader(Shader value) { return shader = value; }
    public Shader getShader() { return shader; }
    public void setTextAlign(Align value) {}
    public void setColor(int value) { color = value; }
    public int getColor() { return color; }
    public void setTextSize(float value) {}
    public float measureText(String text) { return text.length() * 6; }
    public Typeface setTypeface(Typeface face) { return face; }
    public static class FontMetricsInt { public int top, ascent, descent, bottom, leading; }
    public int getFontMetricsInt(FontMetricsInt into) { return 12; }
    public float getTextSize() { return 12; }
    public float ascent() { return -10; }
    public float descent() { return 2; }
    public void setAlpha(int value) {}
    public ColorFilter setColorFilter(ColorFilter filter) { return filter; }
    public boolean hasGlyph(String value) { return true; }
}
