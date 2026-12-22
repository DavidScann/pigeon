package android.widget;

import android.content.Context;
import android.content.res.ColorStateList;

public class CheckBox extends Button {
    private boolean checked;
    public CheckBox(Context context) { super(context); }
    public void setChecked(boolean value) { checked = value; }
    public boolean isChecked() { return checked; }
    public void setButtonTintList(ColorStateList value) {}
}
