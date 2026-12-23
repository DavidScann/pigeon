package android.graphics;

/** Host double: counts how many are built. */
public class LinearGradient extends Shader {
    public static int madeForTest;
    public final int[] colors;
    public final float height;

    public LinearGradient(float x0, float y0, float x1, float y1, int[] colors, float[] positions, TileMode mode) {
        madeForTest++;
        this.colors = colors.clone();
        height = y1 - y0;
    }
}
