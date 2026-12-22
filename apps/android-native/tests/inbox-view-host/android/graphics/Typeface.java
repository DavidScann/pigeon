package android.graphics;

public final class Typeface {
    public static final int NORMAL = 0, BOLD = 1, ITALIC = 2;
    public static final Typeface DEFAULT_BOLD = new Typeface(BOLD);
    private final int style;
    private Typeface(int style) { this.style = style; }
    public static Typeface create(String family, int style) { return new Typeface(style); }
    public int getStyle() { return style; }
}
