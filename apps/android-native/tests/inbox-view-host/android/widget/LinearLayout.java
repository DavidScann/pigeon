package android.widget;

import android.content.Context;
import android.view.ViewGroup;

/** Host double: keeps what a test reads back of a row's arrangement. */
public class LinearLayout extends ViewGroup {
    public static final int VERTICAL = 1;
    private int gravity, orientation;
    public LinearLayout(Context context) { super(context); }
    public void setOrientation(int value) { orientation = value; }
    public int getOrientation() { return orientation; }
    public void setGravity(int value) { gravity = value; }
    public int getGravity() { return gravity; }
    public static class LayoutParams extends ViewGroup.LayoutParams {
        public final float weight;
        public int topMargin, bottomMargin, gravity;
        private int marginStart, marginEnd;
        public LayoutParams(int width, int height) { this(width, height, 0); }
        public LayoutParams(int width, int height, float weight) {
            super(width, height);
            this.weight = weight;
        }
        public void setMarginStart(int value) { marginStart = value; }
        public int getMarginStart() { return marginStart; }
        public void setMarginEnd(int value) { marginEnd = value; }
        public int getMarginEnd() { return marginEnd; }
    }
}
