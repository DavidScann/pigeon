package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Color;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;
import android.widget.GridView;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.List;

/**
 * The emoji picker: category tabs over a grid, with a "recent" tab first once something was chosen.
 * Framework widgets only. What it offers comes from {@link EmojiCatalog}; the recent list is
 * {@link EmojiText#recents} kept per account in the preferences file {@code emoji-recent-<account>}.
 */
final class EmojiPicker {
    interface Listener { void chosen(String emoji); }

    /** Preferences file of one account's recents. Cleared when the account signs out. */
    static String storeName(String account) { return "emoji-recent-" + account; }

    private static final String KEY = "recent";

    private final Activity activity;
    private final SharedPreferences store;
    private final Listener listener;
    private final float density;
    private AlertDialog dialog;
    private GridView grid;
    private String[] shown = new String[0];
    private int selected;

    private EmojiPicker(Activity activity, SharedPreferences store, Listener listener) {
        this.activity = activity;
        this.store = store;
        this.listener = listener;
        this.density = activity.getResources().getDisplayMetrics().density;
    }

    /** Builds the dialog; the caller shows it. {@code listener} runs once, with the emoji, after the dialog closes. */
    static AlertDialog build(Activity activity, SharedPreferences store, Listener listener) {
        return new EmojiPicker(activity, store, listener).create();
    }

    private AlertDialog create() {
        Context context = activity;
        LinearLayout column = new LinearLayout(context);
        column.setOrientation(LinearLayout.VERTICAL);
        HorizontalScrollView scroller = new HorizontalScrollView(context);
        scroller.setHorizontalScrollBarEnabled(false);
        LinearLayout row = new LinearLayout(context);
        scroller.addView(row);
        column.addView(scroller, new LinearLayout.LayoutParams(-1, -2));
        grid = new GridView(context);
        grid.setColumnWidth(dp(46));
        grid.setNumColumns(GridView.AUTO_FIT);
        grid.setPadding(dp(10), dp(8), dp(10), dp(8));
        grid.setAdapter(new BaseAdapter() {
            @Override public int getCount() { return shown.length; }
            @Override public Object getItem(int i) { return shown[i]; }
            @Override public long getItemId(int i) { return i; }
            @Override public View getView(int i, View recycled, ViewGroup parent) {
                TextView cell = recycled == null ? new TextView(activity) : (TextView) recycled;
                cell.setTextSize(26);
                cell.setHeight(dp(48));
                cell.setGravity(Gravity.CENTER);
                cell.setText(shown[i]);
                cell.setContentDescription(shown[i]);
                return cell;
            }
        });
        column.addView(grid, new LinearLayout.LayoutParams(-1, dp(300)));

        List<String> recent = EmojiText.recents(store.getString(KEY, ""));
        int first = recent.isEmpty() ? 0 : -1;
        if (!recent.isEmpty()) row.addView(tab("🕘", "Recent", -1));
        for (int i = 0; i < EmojiCatalog.NAMES.length; i++) row.addView(tab(EmojiCatalog.ICONS[i], EmojiCatalog.NAMES[i], i));
        select(first);

        dialog = new AlertDialog.Builder(activity).setView(column).setNegativeButton("Close", null).create();
        grid.setOnItemClickListener((parent, view, index, id) -> {
            String emoji = shown[index];
            store.edit().putString(KEY, EmojiText.pushRecent(store.getString(KEY, ""), emoji)).apply();
            dialog.dismiss();
            listener.chosen(emoji);
        });
        return dialog;
    }

    private TextView tab(String symbol, String name, int category) {
        TextView tab = new TextView(activity);
        tab.setText(symbol);
        tab.setTextSize(22);
        tab.setGravity(Gravity.CENTER);
        tab.setPadding(dp(12), dp(8), dp(12), dp(8));
        tab.setFocusable(true);
        tab.setContentDescription(name);
        tab.setTag(category);
        tab.setOnClickListener(v -> select(category));
        return tab;
    }

    private void select(int category) {
        selected = category;
        shown = category < 0
                ? EmojiText.recents(store.getString(KEY, "")).toArray(new String[0])
                : EmojiCatalog.category(category);
        ((BaseAdapter) grid.getAdapter()).notifyDataSetChanged();
        grid.setSelection(0);
        // Mark the open tab; the tabs sit in the scroller's one child row.
        LinearLayout row = (LinearLayout) ((HorizontalScrollView) ((LinearLayout) grid.getParent()).getChildAt(0)).getChildAt(0);
        for (int i = 0; i < row.getChildCount(); i++) {
            View tab = row.getChildAt(i);
            boolean open = tab.getTag() instanceof Integer && (Integer) tab.getTag() == selected;
            tab.setBackgroundColor(open ? Color.rgb(222, 236, 255) : Color.TRANSPARENT);
        }
    }

    private int dp(float value) { return Math.round(value * density); }
}
