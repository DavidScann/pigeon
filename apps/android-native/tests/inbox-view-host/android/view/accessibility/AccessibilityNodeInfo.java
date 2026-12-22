package android.view.accessibility;

public class AccessibilityNodeInfo {
    public static final int ACTION_ACCESSIBILITY_FOCUS = 0x40;
    private CharSequence text, hint;
    public void setText(CharSequence value) { text = value; }
    public CharSequence getText() { return text; }
    public void setHintText(CharSequence value) { hint = value; }
    public CharSequence getHintText() { return hint; }
}
