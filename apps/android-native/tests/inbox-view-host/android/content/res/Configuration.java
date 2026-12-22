package android.content.res;

/** Host double: one screen for every context, which a test may change before it builds a view. */
public class Configuration {
    public static Configuration current = new Configuration();
    public int screenWidthDp = 411;
    public float fontScale = 1;
    public int layoutDirection;
    public int getLayoutDirection() { return layoutDirection; }
}
