package android.widget;

import android.content.Context;
import android.graphics.drawable.Drawable;
import android.view.View;
import android.view.ViewGroup;

/** Model first-child positioning and a pending bounds change, without measuring actual rows. */
public class ListView extends ViewGroup {
    private BaseAdapter adapter;
    private int firstVisiblePosition;
    private final View syntheticFirstChild;
    private View secondVisibleForTest;
    public void showNextRowForTest(View row) { secondVisibleForTest = row; }
    private int screenful;
    /** That many rows are on screen. They are not laid out: each stands where the first one does. */
    public void showRowsForTest(int rows) { screenful = rows; }
    private int height;
    private int previousPosition, previousTop;
    private boolean bottom;
    private boolean focused = true;
    private Runnable posted;
    public boolean post(Runnable r) { posted = r; return true; }
    public void runPosted() { Runnable r = posted; posted = null; if (r != null) r.run(); }
    public boolean isShown() { return true; }
    public boolean hasWindowFocus() { return focused; }
    public void onWindowFocusChanged(boolean value) { focused = value; }
    protected void onScrollChanged(int x, int y, int oldX, int oldY) {}

    public ListView(Context context) {
        super(context);
        syntheticFirstChild = new View(context);
    }
    public void setDivider(Drawable divider) {}
    private Drawable selector = new Drawable() {};
    public Drawable getSelector() { return selector; }
    public void setSelector(Drawable value) { selector = value; }
    public void setItemsCanFocus(boolean value) {}
    public void setVerticalScrollBarEnabled(boolean value) {}
    private AbsListView.OnScrollListener scrolled;
    public void setOnScrollListener(AbsListView.OnScrollListener value) { scrolled = value; scrollToForTest(firstVisiblePosition); }
    public void scrollToForTest(int row) {
        firstVisiblePosition = row;
        if (scrolled != null) scrolled.onScroll(null, row, 1, getCount());
    }
    public void setSelection(int position) { setSelectionFromTop(position, 0); }
    public void setStackFromBottom(boolean value) { bottom = value; }
    public boolean isStackFromBottom() { return bottom; }
    public void setAdapter(BaseAdapter value) { adapter = value; }
    public BaseAdapter getAdapter() { return adapter; }
    public int getCount() { return adapter == null ? 0 : adapter.getCount(); }
    @Override public View getChildAt(int position) {
        if (screenful > 0) return position >= 0 && position < getChildCount() ? syntheticFirstChild : null;
        if (position == 1 && getChildCount() > 1) return secondVisibleForTest;
        return position == 0 && getChildCount() > 0 ? syntheticFirstChild : null;
    }
    @Override public int getChildCount() {
        if (getCount() == 0) return 0;
        if (screenful > 0) return Math.min(screenful, getCount() - firstVisiblePosition);
        return secondVisibleForTest != null && firstVisiblePosition + 1 < getCount() ? 2 : 1;
    }
    /** Where the last smooth scroll was headed, for a test. The double arrives at once. */
    private int glidedTo = -1;
    public int glidedToForTest() { return glidedTo; }
    public void smoothScrollToPositionFromTop(int position, int y) {
        glidedTo = position;
        firstVisiblePosition = position;
        syntheticFirstChild.setTop(getListPaddingTop() + y);
    }
    private int stops;
    /** How often a running scroll was ended. */
    public int stopsForTest() { return stops; }
    public void smoothScrollBy(int distance, int duration) { if (distance == 0) stops++; }
    private int scrolledBy;
    /** How far the rows were moved in all. They keep their place in the double. */
    public int scrolledByForTest() { return scrolledBy; }
    public void scrollListBy(int y) { scrolledBy += y; }
    public void setSelectionFromTop(int position, int y) {
        firstVisiblePosition = position;
        syntheticFirstChild.setTop(getListPaddingTop() + y);
    }
    public void layout(int l, int t, int r, int b) {
        // A resize can sync to the old first child before ListView lays out the new pane.
        if (height != 0 && height != b - t && getChildCount() > 0) {
            firstVisiblePosition = previousPosition;
            syntheticFirstChild.setTop(previousTop);
        }
        int old = height;
        height = b - t;
        if (old != height) onSizeChanged(r - l, height, r - l, old);
        layoutChildren();
        previousPosition = firstVisiblePosition;
        previousTop = syntheticFirstChild.getTop();
    }
    private int layouts;
    /** How often the rows were really laid out. */
    public int layoutsForTest() { return layouts; }
    private int grown;
    /** The first row on screen measures this tall at the next layout, as when its picture has loaded. */
    public void growAtLayoutForTest(int height) { grown = height; }
    protected void layoutChildren() {
        layouts++;
        if (grown > 0) syntheticFirstChild.setMeasuredHeightForTest(grown);
        grown = 0;
    }
    protected void onSizeChanged(int w, int h, int oldw, int oldh) {}
    public void requestLayout() {}
    public int getFirstVisiblePosition() { return firstVisiblePosition; }
    public int getLastVisiblePosition() { return firstVisiblePosition + getChildCount() - 1; }
    @Override public int getHeight() { return height; }
    public int getListPaddingBottom() { return 4; }
    public int getPaddingTop() { return 0; }
    // AbsListView adds the selector's inset when positioning the first child.
    public int getListPaddingTop() { return height == 0 ? 0 : 4; }
}
