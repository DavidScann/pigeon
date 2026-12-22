package android.view.accessibility;

public class AccessibilityNodeInfo {
    public static final int ACTION_ACCESSIBILITY_FOCUS = 0x40;
    private CharSequence text, hint;
    private boolean checkable, checked;
    public void setCheckable(boolean value) { checkable = value; }
    public boolean isCheckable() { return checkable; }
    public void setChecked(boolean value) { checked = value; }
    public boolean isChecked() { return checked; }
    public void setText(CharSequence value) { text = value; }
    public CharSequence getText() { return text; }
    public void setHintText(CharSequence value) { hint = value; }
    public CharSequence getHintText() { return hint; }
}
