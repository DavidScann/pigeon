package android.widget;

import android.content.Context;
import android.view.ViewGroup;

/** Host double: keeps the corner a child was put in. */
public class FrameLayout extends ViewGroup {
    public FrameLayout(Context context) { super(context); }
    public static class LayoutParams extends ViewGroup.LayoutParams {
        public int gravity, topMargin, bottomMargin;
        private int marginEnd;
        public LayoutParams(int width, int height) { super(width, height); }
        public LayoutParams(int width, int height, int gravity) {
            super(width, height);
            this.gravity = gravity;
        }
        public void setMarginEnd(int value) { marginEnd = value; }
        public int getMarginEnd() { return marginEnd; }
    }
}
