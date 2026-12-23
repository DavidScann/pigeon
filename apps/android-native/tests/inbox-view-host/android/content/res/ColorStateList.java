package android.content.res;

public class ColorStateList {
    /** The one color this double was made of. */
    public final int colorForTest;
    private ColorStateList(int color) { colorForTest = color; }
    public static ColorStateList valueOf(int color) { return new ColorStateList(color); }
}
