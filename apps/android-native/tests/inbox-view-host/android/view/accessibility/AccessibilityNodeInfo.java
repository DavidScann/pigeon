package android.view.accessibility;

public class AccessibilityNodeInfo {
    public static final int ACTION_ACCESSIBILITY_FOCUS = 0x40;
    public static final class AccessibilityAction {
        private final int id;
        private final CharSequence label;
        public AccessibilityAction(int id, CharSequence label) { this.id = id; this.label = label; }
        public int getId() { return id; }
        public CharSequence getLabel() { return label; }
    }
    private final java.util.List<AccessibilityAction> actions = new java.util.ArrayList<>();
    public void addAction(AccessibilityAction action) { actions.add(action); }
    public java.util.List<AccessibilityAction> getActionList() { return actions; }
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
