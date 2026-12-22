package android.view.accessibility;

public class AccessibilityNodeInfo {
    private CharSequence text, hint;
    public void setText(CharSequence value) { text = value; }
    public CharSequence getText() { return text; }
    public void setHintText(CharSequence value) { hint = value; }
    public CharSequence getHintText() { return hint; }
}
