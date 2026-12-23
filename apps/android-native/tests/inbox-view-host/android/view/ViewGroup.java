package android.view;

import android.content.Context;
import java.util.ArrayList;
import java.util.List;

public class ViewGroup extends View implements ViewParent {
    public static class LayoutParams {
        public static final int MATCH_PARENT = -1, WRAP_CONTENT = -2;
        public int width;
        public int height;
        public LayoutParams(int width, int height) { this.width = width; this.height = height; }
    }

    private final List<View> children = new ArrayList<View>();

    private boolean clipToPadding = true;
    public void setClipToPadding(boolean value) { clipToPadding = value; }
    public void setClipChildren(boolean value) {}
    public boolean getClipToPadding() { return clipToPadding; }
    public ViewGroup(Context context) { super(context); }
    public void addView(View view) { children.add(view); view.attachTo(this); }
    public void addView(View view, LayoutParams layout) { view.setLayoutParams(layout); children.add(view); view.attachTo(this); }
    public void removeView(View view) { if (children.remove(view)) view.attachTo(null); }
    public void addView(View view, int index, LayoutParams layout) { view.setLayoutParams(layout); children.add(index, view); view.attachTo(this); }
    public int indexOfChild(View view) { return children.indexOf(view); }
    public void removeAllViews() {
        for (View view : new ArrayList<View>(children)) removeView(view);
    }
    public View getChildAt(int position) { return position < 0 || position >= children.size() ? null : children.get(position); }
    public int getChildCount() { return children.size(); }
}
