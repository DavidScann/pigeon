package android.widget;

import android.content.Context;

/** Host double: the checked state, and a listener that hears only changes, as Android's does. */
public class CompoundButton extends Button {
    public interface OnCheckedChangeListener { void onCheckedChanged(CompoundButton button, boolean checked); }
    private boolean checked;
    private OnCheckedChangeListener listener;
    public CompoundButton(Context context) { super(context); }
    public void setOnCheckedChangeListener(OnCheckedChangeListener value) { listener = value; }
    public void setChecked(boolean value) {
        if (checked == value) return;
        checked = value;
        if (listener != null) listener.onCheckedChanged(this, value);
    }
    public boolean isChecked() { return checked; }
}
