package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.SharedPreferences;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.BaseAdapter;
import android.widget.EditText;
import android.widget.GridView;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** Offline emoji search, category tabs, a long-press tone chooser and account-local recents. */
final class EmojiPicker {
    interface Listener { void chosen(String emoji); }
    static String storeName(String account) { return "emoji-recent-" + account; }
    static final String KEY = "recent";
    private final Activity activity;
    private final SharedPreferences store;
    private final Listener listener;
    private final float density;
    private final Palette palette;
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private AlertDialog dialog, tones;
    private GridView grid;
    private LinearLayout tabs;
    private EditText query;
    private TextView empty;
    private String[] shown = new String[0];
    private int selected;
    private boolean closed, chosen;
    private long generation;
    private final Runnable search = () -> search();

    private EmojiPicker(Activity activity, SharedPreferences store, Listener listener) {
        this.activity = activity;
        this.store = store;
        this.listener = listener;
        this.density = activity.getResources().getDisplayMetrics().density;
        this.palette = Palette.forUiMode(activity.getResources().getConfiguration().uiMode);
    }

    /** With {@code typing} the search box has the cursor and the keyboard from the start. */
    static AlertDialog build(Activity activity, SharedPreferences store, boolean typing, Listener listener) {
        return new EmojiPicker(activity, store, listener).create(typing);
    }

    /** The skin tones of one emoji, for this pop-up and the panel under the composer. Not yet shown. */
    static AlertDialog tones(Activity activity, String[] choices, Listener listener) {
        String[] labels = new String[choices.length];
        for (int i=0; i<labels.length; ++i) labels[i] = choices[i] + "  " + EmojiSearch.TONES[i];
        return new AlertDialog.Builder(activity).setTitle("Skin tone")
                .setItems(labels, (d, which) -> listener.chosen(choices[which]))
                .setNegativeButton("Cancel", null).create();
    }

    private AlertDialog create(boolean typing) {
        LinearLayout column = new LinearLayout(activity);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setBackgroundColor(palette.background);
        column.setFocusableInTouchMode(true);
        column.requestFocus();
        query = new EditText(activity);
        query.setSingleLine(true);
        query.setHint("Search emoji");
        query.setContentDescription("Search emoji by name or symbol");
        query.setTextColor(palette.ink);
        query.setHintTextColor(palette.muted);
        query.setPadding(dp(16), dp(12), dp(16), dp(12));
        query.setSaveEnabled(false);
        query.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        query.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        query.setImeOptions(EditorInfo.IME_ACTION_DONE | EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING);
        query.setFilters(new InputFilter[]{ new InputFilter.LengthFilter(64) });
        column.addView(query, new LinearLayout.LayoutParams(-1,-2));

        HorizontalScrollView scroller = new HorizontalScrollView(activity);
        scroller.setHorizontalScrollBarEnabled(false);
        tabs = new LinearLayout(activity);
        scroller.addView(tabs);
        column.addView(scroller, new LinearLayout.LayoutParams(-1, -2));
        grid = new GridView(activity);
        grid.setColumnWidth(dp(48));
        grid.setNumColumns(GridView.AUTO_FIT);
        grid.setPadding(dp(10), dp(8), dp(10), dp(8));
        grid.setAdapter(new BaseAdapter() {
            @Override public int getCount() { return shown.length; }
            @Override public Object getItem(int i) { return shown[i]; }
            @Override public long getItemId(int i) { return i; }
            @Override public View getView(int i, View recycled, ViewGroup parent) {
                TextView cell = recycled == null ? new TextView(activity) : (TextView) recycled;
                cell.setTextSize(26);
                // Emoji take the text color's opacity, and the theme's own is half see-through.
                cell.setTextColor(palette.ink);
                cell.setHeight(dp(48));
                cell.setGravity(Gravity.CENTER);
                cell.setText(shown[i]);
                cell.setContentDescription(shown[i] + (EmojiSearch.hasVariants(shown[i]) ? ". Hold for skin tones" : ""));
                cell.setTag(shown[i]);
                return cell;
            }
        });
        empty = new TextView(activity);
        empty.setGravity(Gravity.CENTER);
        empty.setTextColor(palette.muted);
        empty.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        column.addView(empty, new LinearLayout.LayoutParams(-1,-2));
        column.addView(grid, new LinearLayout.LayoutParams(-1,dp(300),1));

        List<String> recent = EmojiText.recents(store.getString(KEY, ""));
        if (!recent.isEmpty()) tabs.addView(tab("🕘", "Recent", -1));
        for (int i=0; i<EmojiCatalog.NAMES.length; ++i) tabs.addView(tab(EmojiCatalog.ICONS[i], EmojiCatalog.NAMES[i], i));
        showCategory(recent.isEmpty() ? 0 : -1);
        query.addTextChangedListener(new TextWatcher() {
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            public void onTextChanged(CharSequence s, int start, int before, int count) {}
            public void afterTextChanged(Editable text) {
                ++generation;
                query.removeCallbacks(search);
                if (text.toString().trim().isEmpty()) showCategory(selected);
                else {
                    display(new String[0], "Searching…", false);
                    query.postDelayed(search, 90);
                }
            }
        });
        dialog = new AlertDialog.Builder(activity).setView(column).setNegativeButton("Close", null).create();
        dialog.setOnDismissListener(d -> {
            closed = true;
            ++generation;
            query.removeCallbacks(search);
            worker.shutdownNow();
            if (tones != null) tones.dismiss();
        });
        grid.setOnItemClickListener((parent, view, index, id) -> {
            if (current(view, index)) choose(shown[index]);
        });
        grid.setOnItemLongClickListener((parent, view, index, id) -> {
            if (!current(view, index)) return true;
            String[] choices = EmojiSearch.variants(shown[index]);
            if (choices == null) return false;
            tones = tones(activity, choices, this::choose);
            tones.show();
            return true;
        });
        if (typing) {
            query.requestFocus();
            dialog.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_VISIBLE
                    | WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        }
        return dialog;
    }

    private boolean current(View cell, int index) {
        return index>=0 && index<shown.length && shown[index].equals(cell.getTag());
    }

    private void choose(String emoji) {
        if (closed || chosen || !dialog.isShowing() || activity.isDestroyed() || activity.isFinishing()
                || MessengerSyncState.signingOut) return;
        chosen = true;
        store.edit().putString(KEY, EmojiText.pushRecent(store.getString(KEY, ""), emoji)).apply();
        dialog.dismiss();
        listener.chosen(emoji);
    }

    private void search() {
        if (closed || !dialog.isShowing()) return;
        String value = query.getText().toString();
        long version = generation;
        worker.execute(() -> {
            String[] matches = EmojiSearch.matches(value);
            activity.runOnUiThread(() -> {
                if (!closed && generation == version && dialog.isShowing()) display(matches, "No matching emoji", false);
            });
        });
    }

    private TextView tab(String symbol, String name, int category) {
        TextView tab = new TextView(activity);
        tab.setText(symbol);
        tab.setTextSize(22);
        tab.setTextColor(palette.ink);
        tab.setGravity(Gravity.CENTER);
        tab.setLayoutParams(new LinearLayout.LayoutParams(dp(48),dp(48)));
        tab.setFocusable(true);
        tab.setContentDescription(name);
        tab.setTag(category);
        tab.setOnClickListener(v -> {
            selected = category;
            if (query.length()>0) query.setText("");
            else showCategory(category);
        });
        return tab;
    }

    private void showCategory(int category) {
        selected = category;
        display(category < 0 ? EmojiText.recents(store.getString(KEY, "")).toArray(new String[0])
                : EmojiCatalog.category(category), "", true);
    }

    private void display(String[] values, String message, boolean category) {
        shown = values;
        empty.setVisibility(values.length==0 ? View.VISIBLE : View.GONE);
        empty.setText(values.length==0 ? message : "");
        // Back to the top. After a touch, a changed adapter keeps the old place whatever selection is asked for.
        grid.setAdapter(grid.getAdapter());
        for (int i=0; i<tabs.getChildCount(); ++i) {
            View tab = tabs.getChildAt(i);
            boolean open = category && (Integer)tab.getTag() == selected;
            tab.setSelected(open);
            tab.setBackgroundColor(open ? palette.chip : android.graphics.Color.TRANSPARENT);
        }
    }

    private int dp(float value) { return Math.round(value * density); }
}
