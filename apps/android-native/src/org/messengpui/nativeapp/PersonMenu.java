package org.messengpui.nativeapp;

import android.app.Activity;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;
import android.widget.ListPopupWindow;
import android.widget.ListView;
import android.widget.TextView;
import java.util.List;
import java.util.function.Consumer;

/** A short menu at the picture beside a message, as Messenger has it. Android places it where there is room. */
final class PersonMenu {
    private PersonMenu() {}

    static void show(Activity activity, View anchor, List<String> labels, Palette palette, Consumer<String> chosen) {
        int edge = ScreenParts.dp(activity, 16), row = ScreenParts.dp(activity, 48);
        GradientDrawable ground = new GradientDrawable();
        ground.setColor(palette.surface);
        ground.setCornerRadius(edge);
        ListPopupWindow menu = new ListPopupWindow(activity);
        menu.setBackgroundDrawable(ground);
        menu.setAnchorView(anchor);
        menu.setWidth(ScreenParts.dp(activity, 196));
        menu.setModal(true);
        menu.setAdapter(new BaseAdapter() {
            @Override public int getCount() { return labels.size(); }
            @Override public String getItem(int at) { return labels.get(at); }
            @Override public long getItemId(int at) { return at; }
            @Override public View getView(int at, View recycled, ViewGroup parent) {
                TextView view = recycled instanceof TextView ? (TextView) recycled : new TextView(activity);
                view.setText(getItem(at));
                view.setTextSize(16);
                view.setTextColor(palette.ink);
                view.setGravity(Gravity.CENTER_VERTICAL);
                view.setMinimumHeight(row);
                view.setPadding(edge, 0, edge, 0);
                return ScreenParts.fromStart(view);
            }
        });
        menu.setOnItemClickListener((parent, view, at, id) -> {
            menu.dismiss();
            chosen.accept(labels.get(at));
        });
        menu.show();
        ListView list = menu.getListView();
        if (list == null) return;
        list.setDivider(null);
        // A pressed row keeps inside the round corners.
        list.setBackground(ground.getConstantState().newDrawable());
        list.setClipToOutline(true);
    }
}
