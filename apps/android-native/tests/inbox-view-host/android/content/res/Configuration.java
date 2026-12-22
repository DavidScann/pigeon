package android.content.res;

/** Host double: one screen for every context, which a test may change before it builds a view. */
public class Configuration {
    public static Configuration current = new Configuration();
    public static final int UI_MODE_TYPE_NORMAL = 0x01;
    public static final int UI_MODE_NIGHT_MASK = 0x30, UI_MODE_NIGHT_NO = 0x10, UI_MODE_NIGHT_YES = 0x20;
    public int uiMode = UI_MODE_TYPE_NORMAL | UI_MODE_NIGHT_NO;
    public int screenWidthDp = 411;
    public float fontScale = 1;
    public int layoutDirection;
    public int getLayoutDirection() { return layoutDirection; }
}
