package org.messengpui.nativeapp;

import android.content.Context;
import android.view.View;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ListView;

/** Stands in for the real one, which needs measuring and touches. It keeps the order of the views and what was asked. */
final class ListStage extends FrameLayout {
    interface Place {
        boolean moves();
        void put(int row, int top);
    }

    private final LinearLayout head;
    boolean floats;

    ListStage(Context context, View area, ListView rows, Place place) {
        super(context);
        head = new LinearLayout(context);
        head.setOrientation(LinearLayout.VERTICAL);
        addView(area, new LayoutParams(-1, -1));
        addView(head, new LayoutParams(-1, -2));
    }

    LinearLayout head() { return head; }
    void floats(boolean value) { floats = value; }
    void overRows(View view) {}
}
