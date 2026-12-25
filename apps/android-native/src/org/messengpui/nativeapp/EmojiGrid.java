package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Typeface;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.AbsListView;
import android.widget.BaseAdapter;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/**
 * Every emoji in one list, section after section under its title, with a key for each section below it. The
 * keys follow the list. The emoji used lately stand first.
 */
final class EmojiGrid extends LinearLayout {
    interface Listener {
        void chosen(String emoji);
        /** A long press on an emoji that takes a skin tone. */
        void tones(View cell, String[] choices);
        /** Marks a key or an emoji while it is pressed. */
        default void press(View view) {}
    }

    static final PanelKey.Icon[] ICONS = {PanelKey.Icon.FACE, PanelKey.Icon.PAW, PanelKey.Icon.FOOD, PanelKey.Icon.BALL,
            PanelKey.Icon.CAR, PanelKey.Icon.BULB, PanelKey.Icon.SIGNS, PanelKey.Icon.FLAG};
    private static final int CELL_DP = 44, ROW_DP = 48;

    private final Palette palette;
    private final float density;
    private final Listener listener;
    private final ListView list;
    /** The section keys, and beside them what the owner adds. */
    final LinearLayout keys;
    private List<String> recents = Collections.emptyList();
    /** One title, or the emoji of one line. */
    private final List<Object> rows = new ArrayList<>();
    /** Where each section starts; the first is that of the recents, or -1 without any. */
    private final int[] starts = new int[ICONS.length + 1];
    private int columns = 8;

    EmojiGrid(Context context, Palette palette, float density, Listener listener) {
        super(context);
        this.palette = palette;
        this.density = density;
        this.listener = listener;
        setOrientation(VERTICAL);
        list = new ListView(context);
        list.setDivider(null);
        list.setItemsCanFocus(true);
        list.setVerticalScrollBarEnabled(false);
        list.setPadding(dp(4), 0, dp(4), 0);
        list.setAdapter(adapter);
        addView(list, new LayoutParams(-1, 0, 1));
        keys = new LinearLayout(context);
        keys.setGravity(Gravity.CENTER_VERTICAL);
        keys.setPadding(dp(4), 0, dp(4), 0);
        for (int i = 0; i <= ICONS.length; i++) {
            int section = i;
            PanelKey key = key(context, i == 0 ? PanelKey.Icon.CLOCK : ICONS[i - 1],
                    i == 0 ? "Recently used" : EmojiCatalog.NAMES[i - 1], palette, density);
            key.setOnClickListener(view -> show(section));
            listener.press(key);
            keys.addView(key, new LayoutParams(0, dp(48), 1));
        }
        addView(keys, new LayoutParams(-1, dp(48)));
        lay();
        // Asks at once, so the keys have to be there.
        list.setOnScrollListener(new AbsListView.OnScrollListener() {
            @Override public void onScrollStateChanged(AbsListView view, int state) {}
            @Override public void onScroll(AbsListView view, int first, int visible, int total) { mark(first); }
        });
    }

    /** A key for the bar under a page of the panel. */
    static PanelKey key(Context context, PanelKey.Icon icon, String name, Palette palette, float density) {
        return new PanelKey(context, icon, name, density, palette.muted, palette.ink, palette.surface, 32);
    }

    /** The emoji used lately, newest first. The list goes back to its top. */
    void recents(List<String> used) {
        recents = new ArrayList<>(used);
        lay();
        list.setSelection(0);
        mark(0);
    }

    private void lay() {
        rows.clear();
        starts[0] = recents.isEmpty() ? -1 : 0;
        if (!recents.isEmpty()) section("Recently used", recents.toArray(new String[0]));
        for (int i = 0; i < ICONS.length; i++) {
            starts[i + 1] = rows.size();
            section(EmojiCatalog.NAMES[i], EmojiGlyphs.section(i));
        }
        keys.getChildAt(0).setVisibility(recents.isEmpty() ? GONE : VISIBLE);
        adapter.notifyDataSetChanged();
    }

    private void section(String title, String[] emoji) {
        rows.add(title);
        for (int from = 0; from < emoji.length; from += columns)
            rows.add(java.util.Arrays.copyOfRange(emoji, from, Math.min(emoji.length, from + columns)));
    }

    private void show(int section) {
        list.setSelectionFromTop(starts[section], 0);
        mark(starts[section]);
    }

    /** Marks the key of the section that holds this row. */
    private void mark(int row) {
        int section = starts[0] < 0 ? 1 : 0;
        while (section < ICONS.length && starts[section + 1] <= row) section++;
        for (int i = 0; i <= ICONS.length; i++) ((PanelKey) keys.getChildAt(i)).select(i == section);
    }

    @Override protected void onSizeChanged(int width, int height, int before, int tall) {
        super.onSizeChanged(width, height, before, tall);
        int fit = Math.max(4, (width - dp(8)) / dp(CELL_DP));
        if (fit == columns || width == 0) return;
        columns = fit;
        // A list cannot take new rows while it is being laid out.
        post(this::lay);
    }

    private final BaseAdapter adapter = new BaseAdapter() {
        @Override public int getCount() { return rows.size(); }
        @Override public Object getItem(int i) { return rows.get(i); }
        @Override public long getItemId(int i) { return i; }
        @Override public int getViewTypeCount() { return 2; }
        @Override public int getItemViewType(int i) { return rows.get(i) instanceof String ? 0 : 1; }
        @Override public boolean areAllItemsEnabled() { return false; }
        @Override public boolean isEnabled(int i) { return false; }
        @Override public View getView(int i, View recycled, ViewGroup parent) {
            Object row = rows.get(i);
            return row instanceof String ? title((String) row, (TextView) recycled) : line((String[]) row, (LinearLayout) recycled);
        }
    };

    private View title(String text, TextView recycled) {
        TextView title = recycled != null ? recycled : new TextView(getContext());
        if (recycled == null) {
            title.setTextSize(14);
            title.setTextColor(palette.muted);
            title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
            title.setPadding(dp(12), dp(12), dp(12), dp(4));
            if (android.os.Build.VERSION.SDK_INT >= 28) title.setAccessibilityHeading(true);
        }
        title.setText(text);
        return title;
    }

    private View line(String[] emoji, LinearLayout recycled) {
        // Turning the phone gives another number of cells.
        LinearLayout line = recycled != null && recycled.getChildCount() == columns ? recycled : new LinearLayout(getContext());
        for (int i = line.getChildCount(); i < columns; i++) {
            TextView cell = new TextView(getContext()) {
                @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
            };
            cell.setTextSize(26);
            // Emoji take the text color's opacity, and the theme's own is half see-through.
            cell.setTextColor(palette.ink);
            cell.setGravity(Gravity.CENTER);
            cell.setIncludeFontPadding(false);
            cell.setMaxLines(1);
            listener.press(cell);
            line.addView(cell, new LayoutParams(0, dp(ROW_DP), 1));
        }
        for (int i = 0; i < columns; i++) bind((TextView) line.getChildAt(i), i < emoji.length ? emoji[i] : null);
        return line;
    }

    private void bind(TextView cell, String emoji) {
        cell.setVisibility(emoji == null ? INVISIBLE : VISIBLE);
        if (emoji == null) return;
        cell.setText(emoji);
        boolean tones = EmojiSearch.hasVariants(emoji);
        cell.setContentDescription(emoji + (tones ? ". Hold for skin tones" : ""));
        cell.setOnClickListener(view -> listener.chosen(emoji));
        cell.setOnLongClickListener(!tones ? null : view -> {
            listener.tones(cell, EmojiSearch.variants(emoji));
            return true;
        });
        cell.setLongClickable(tones);
    }

    private int dp(int value) { return Math.round(value * density); }

    int rowsForTest() { return rows.size(); }
    Object rowForTest(int row) { return rows.get(row); }
    View viewForTest(int row) { return adapter.getView(row, null, list); }
    int topForTest() { return list.getFirstVisiblePosition(); }
}
