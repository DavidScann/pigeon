package android.widget;

import android.content.Context;
import android.view.View;
import android.view.ViewGroup;

/** Host double: binds every item when asked, with no layout or recycling. */
public class GridView extends ViewGroup {
    public static final int AUTO_FIT = -1, STRETCH_COLUMN_WIDTH = 2;
    private BaseAdapter adapter;
    public GridView(Context context) { super(context); }
    public void setColumnWidth(int value) {}
    public void setNumColumns(int value) {}
    public void setStretchMode(int value) {}
    public void setSelection(int position) {}
    public void setAdapter(BaseAdapter value) { adapter = value; }
    public BaseAdapter getAdapter() { return adapter; }
    public int countForTest() { return adapter.getCount(); }
    public View cellForTest(int position) { return adapter.getView(position, null, this); }
}
