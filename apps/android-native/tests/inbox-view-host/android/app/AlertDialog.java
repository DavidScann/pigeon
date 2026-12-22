package android.app;

import android.content.Context;
import android.content.DialogInterface;

/** Host double: keeps what a question says and lets a test answer it. */
public class AlertDialog implements DialogInterface {
    public static AlertDialog last;
    public static int shown;
    public CharSequence title, message, negative, positive;
    private OnClickListener no, yes;
    private boolean showing;
    public boolean isShowing() { return showing; }
    @Override public void dismiss() { showing = false; }
    @Override public void cancel() { showing = false; }
    public void answerForTest(boolean confirm) {
        if (!showing) throw new AssertionError("the question is not open");
        showing = false;
        OnClickListener chosen = confirm ? yes : no;
        if (chosen != null) chosen.onClick(this, confirm ? BUTTON_POSITIVE : BUTTON_NEGATIVE);
    }

    public static class Builder {
        private final AlertDialog made = new AlertDialog();
        public Builder(Context context) {}
        public Builder setTitle(CharSequence value) { made.title = value; return this; }
        public Builder setMessage(CharSequence value) { made.message = value; return this; }
        public Builder setNegativeButton(CharSequence label, OnClickListener click) {
            made.negative = label;
            made.no = click;
            return this;
        }
        public Builder setPositiveButton(CharSequence label, OnClickListener click) {
            made.positive = label;
            made.yes = click;
            return this;
        }
        public AlertDialog show() {
            made.showing = true;
            shown++;
            return last = made;
        }
    }
}
