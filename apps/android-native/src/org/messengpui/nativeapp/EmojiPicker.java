package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.SharedPreferences;
import android.graphics.drawable.GradientDrawable;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.BaseAdapter;
import android.widget.EditText;
import android.widget.GridView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** Every emoji by section with an offline search, a long-press tone chooser and account-local recents. */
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
    private AlertDialog dialog;
    private android.widget.PopupWindow tones;
    private GridView grid;
    private EmojiGrid sections;
    private EditText query;
    private TextView empty;
    private String[] shown = new String[0];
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

    static AlertDialog build(Activity activity, SharedPreferences store, Listener listener) {
        return new EmojiPicker(activity, store, listener).create();
    }

    private AlertDialog create() {
        LinearLayout column = new LinearLayout(activity);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setPadding(0, dp(16), 0, dp(8));
        column.setFocusableInTouchMode(true);
        column.requestFocus();
        query = new EditText(activity);
        query.setSingleLine(true);
        query.setHint("Search emoji");
        query.setContentDescription("Search emoji by name or symbol");
        query.setSaveEnabled(false);
        query.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        query.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        query.setImeOptions(EditorInfo.IME_ACTION_DONE);
        query.setFilters(new InputFilter[]{ new InputFilter.LengthFilter(64) });
        ScreenParts.searchBox(column, query, palette, 16);

        grid = new GridView(activity);
        grid.setColumnWidth(dp(48));
        grid.setNumColumns(GridView.AUTO_FIT);
        grid.setPadding(dp(8), dp(8), dp(8), dp(8));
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
        empty.setPadding(dp(16), dp(24), dp(16), dp(24));
        empty.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        column.addView(empty, new LinearLayout.LayoutParams(-1,-2));
        column.addView(grid, new LinearLayout.LayoutParams(-1,dp(400),1));
        sections = new EmojiGrid(activity, palette, density, new EmojiGrid.Listener() {
            @Override public void chosen(String emoji) { choose(emoji); }
            @Override public void tones(View cell, String[] choices) { offer(cell, choices); }
            @Override public void press(View view) { PressMark.round(view, palette); }
        });
        sections.recents(EmojiGlyphs.only(EmojiText.recents(store.getString(KEY, ""))));
        column.addView(sections, new LinearLayout.LayoutParams(-1,dp(400),1));
        display(null, "");
        query.addTextChangedListener(new TextWatcher() {
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            public void onTextChanged(CharSequence s, int start, int before, int count) {}
            public void afterTextChanged(Editable text) {
                ++generation;
                query.removeCallbacks(search);
                if (text.toString().trim().isEmpty()) display(null, "");
                else {
                    display(new String[0], "Searching…");
                    query.postDelayed(search, 90);
                }
            }
        });
        dialog = new AlertDialog.Builder(activity).setView(column).create();
        toBottom();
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
            offer(view, choices);
            return true;
        });
        return dialog;
    }

    /** A sheet from the bottom edge, as the attachment choices are: a tap beside it or Back closes it. */
    private void toBottom() {
        // Made first: making it sets the window's own size, over any asked for before.
        dialog.create();
        GradientDrawable ground = new GradientDrawable();
        ground.setColor(palette.background);
        float corner = dp(28);
        ground.setCornerRadii(new float[]{corner, corner, corner, corner, 0, 0, 0, 0});
        Window window = dialog.getWindow();
        window.setBackgroundDrawable(ground);
        window.setGravity(Gravity.BOTTOM);
        window.setWindowAnimations(android.R.style.Animation_InputMethod);
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        window.setLayout(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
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
            String[] matches = EmojiGlyphs.only(EmojiSearch.matches(value));
            activity.runOnUiThread(() -> {
                if (!closed && generation == version && dialog.isShowing()) display(matches, "No emoji found");
            });
        });
    }

    private void offer(View cell, String[] choices) {
        tones = TonePopup.show(activity, cell, choices, palette, this::choose);
    }

    /** What a search found, or for null every emoji by section. */
    private void display(String[] values, String message) {
        shown = values == null ? new String[0] : values;
        sections.setVisibility(values == null ? View.VISIBLE : View.GONE);
        grid.setVisibility(values != null && values.length > 0 ? View.VISIBLE : View.GONE);
        empty.setVisibility(values != null && values.length == 0 ? View.VISIBLE : View.GONE);
        empty.setText(values != null && values.length == 0 ? message : "");
        // Back to the top. After a touch, a changed adapter keeps the old place whatever selection is asked for.
        grid.setAdapter(grid.getAdapter());
    }

    private int dp(float value) { return Math.round(value * density); }
}
