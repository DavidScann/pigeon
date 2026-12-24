package org.messengpui.nativeapp;

import android.content.Context;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;
import android.widget.GridView;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.Collections;
import java.util.List;
import java.util.function.Consumer;

/**
 * The emoji and sticker panel under the composer, in the keyboard's place. {@link ComposerPanelState} decides
 * whether it is open and how tall it is; this view draws it. An implementation choice: the panel, its two tabs
 * and its two keys are not taken from a capture of the reference app.
 */
final class ComposerPanel extends LinearLayout {
    /** What the panel needs from the screen it is on, kept apart so that its behaviour can be tested. */
    interface Host {
        /** The keyboard's height above the navigation bar in {@code anchor}'s window now, or 0. */
        int keyboard(View anchor);
        /** Runs {@code changed} whenever the keyboard's height in {@code anchor}'s window changes. */
        void watch(View anchor, Runnable changed);
        int screenHeight();
        boolean landscape();
        /** True when typing needs no keyboard on screen. One may still arrive. */
        boolean hardwareKeyboard();
        /** The keyboard's height last seen in this orientation, or 0. */
        int remembered(boolean landscape);
        void remember(boolean landscape, int px);
        /** The account's recently used emoji, newest first. */
        List<String> recents();
        void used(String emoji);
        /** Offers the skin tones of one emoji and hands back the one picked. */
        void tones(String[] choices, Consumer<String> chosen);
        /** Draws the search key, which is on the bar by then. */
        default void styleSearch(TextView search) {}
        /**
         * Puts the chat's recent and favorite stickers in {@code into}; a pick is confirmed before anything is
         * sent. Returns what stops the loading and lets go of the pictures.
         */
        Runnable stickers(String thread, NativeSendBar bar, long generation, LinearLayout into);
    }

    /** What the panel asks of the composer above it. */
    interface Keys {
        void insert(String emoji);
        /** One press of the keyboard's delete key in the box. */
        void delete();
        void search();
        /** The GIF key: the search for a GIF to send. It opens a window of its own and leaves the panel as it is. */
        default void gifs() {}
        /** The panel opened, changed tab or closed. */
        void changed();
    }

    private final ComposerPanelState state = new ComposerPanelState();
    private final Host host;
    private final Keys keys;
    private final Palette palette;
    private final float density;
    private TextView emojiTab, stickerTab, gifKey, search, delete;
    private LinearLayout emojiPage, stickerPage, categories;
    private GridView grid;
    private TextView empty;
    private String[] shown = new String[0];
    /** The category on show; -1 is the recently used. */
    private int category;
    private Runnable closeStickers;
    /** What the sticker page was filled for, so that it is filled again when that changes. */
    private String stickersFor;
    private final Runnable waited = () -> {
        if (state.gaveUp()) sync();
    };

    ComposerPanel(Context context, Host host, Palette palette, float density, Keys keys) {
        super(context);
        this.host = host;
        this.keys = keys;
        this.palette = palette;
        this.density = density;
        setOrientation(VERTICAL);
        setBackgroundColor(palette.background);
        setVisibility(View.GONE);
    }

    boolean open() { return state.open(); }

    /** Opens on a tab, closing the keyboard. Returns what the caller should ask of the keyboard. */
    ComposerPanelState.Keys show(ComposerPanelState.Tab tab) {
        look();
        if (!state.open()) pickCategory(host.recents().isEmpty() ? 0 : -1);
        state.show(tab);
        removeCallbacks(waited);
        sync();
        return ComposerPanelState.Keys.HIDE;
    }

    /** The emoji key: the keyboard when the panel is open, else the panel. */
    ComposerPanelState.Keys key() {
        if (!state.open() || state.returning()) return show(ComposerPanelState.Tab.EMOJI);
        return toKeyboard();
    }

    ComposerPanelState.Keys toKeyboard() {
        // Both kinds of keyboard can be in use. One that has been on this screen before is waited for.
        ComposerPanelState.Keys wanted = state.toKeyboard(
                host.hardwareKeyboard() && host.remembered(host.landscape()) == 0);
        if (state.returning()) postDelayed(waited, ComposerPanelState.RETURN_MS);
        sync();
        return wanted;
    }

    /** Something covers the composer: stop waiting for a keyboard, which would now not come, and stay as tall. */
    void hold() {
        if (!state.returning()) return;
        removeCallbacks(waited);
        state.show(state.tab());
        sync();
    }

    /** Returns whether there was a panel to close. */
    boolean close() {
        if (!state.close()) return false;
        removeCallbacks(waited);
        sync();
        return true;
    }

    /** The keyboard's height changed: remember it, and let a keyboard that arrived take the panel's place. */
    void keyboardMoved() {
        if (look()) {
            removeCallbacks(waited);
            sync();
        } else if (state.open()) requestLayout();
    }

    /** Reads the keyboard's height. Returns whether its arrival closed the panel. */
    private boolean look() {
        int px = host.keyboard(this);
        int minimum = minimum();
        if (px >= minimum && px != host.remembered(host.landscape())) host.remember(host.landscape(), px);
        return state.keyboard(px, minimum);
    }

    private int minimum() { return dp(ComposerPanelState.MIN_KEYBOARD_DP); }

    @Override protected void onMeasure(int width, int height) {
        // Read in the measure pass that follows the window's new size, so the composer never drops and returns.
        if (state.open() && look()) post(this::sync);
        boolean landscape = host.landscape();
        int target = ComposerPanelState.target(host.remembered(landscape), host.screenHeight(), landscape, density);
        super.onMeasure(width, MeasureSpec.makeMeasureSpec(state.height(target, host.keyboard(this)), MeasureSpec.EXACTLY));
    }

    /** Draws the state: what is on show, what is let go, and what the composer is told. */
    private void sync() {
        if (state.open()) {
            build();
            boolean stickers = state.tab() == ComposerPanelState.Tab.STICKERS;
            mark(emojiTab, !stickers);
            mark(stickerTab, stickers);
            emojiPage.setVisibility(stickers ? View.GONE : View.VISIBLE);
            stickerPage.setVisibility(stickers ? View.VISIBLE : View.GONE);
            search.setVisibility(stickers ? View.GONE : View.VISIBLE);
            delete.setVisibility(stickers ? View.GONE : View.VISIBLE);
            if (!stickers) releaseStickers();
            setVisibility(View.VISIBLE);
            requestLayout();
        } else {
            releaseStickers();
            setVisibility(View.GONE);
        }
        keys.changed();
    }

    /**
     * Fills the sticker page for this chat and composer generation, or says why it cannot. Stickers are only read
     * once their tab is opened, and are read again when the chat or its route changes.
     */
    void stickers(String thread, NativeSendBar bar, long generation, String refusal) {
        if (!state.open() || state.tab() != ComposerPanelState.Tab.STICKERS) return;
        String wanted = thread + "\n" + generation + "\n" + refusal;
        if (wanted.equals(stickersFor)) return;
        releaseStickers();
        stickersFor = wanted;
        if (refusal == null) closeStickers = host.stickers(thread, bar, generation, stickerPage);
        else {
            TextView note = note();
            note.setText(refusal);
            stickerPage.addView(note, new LayoutParams(-1, -2));
        }
    }

    private void releaseStickers() {
        if (closeStickers != null) closeStickers.run();
        closeStickers = null;
        stickersFor = null;
        if (stickerPage != null) stickerPage.removeAllViews();
    }

    private void build() {
        if (emojiTab != null) return;
        Context context = getContext();
        LinearLayout top = new LinearLayout(context);
        top.setGravity(Gravity.CENTER_VERTICAL);
        search = tool("\uD83D\uDD0D", "Search emoji");
        search.setOnClickListener(v -> keys.search());
        top.addView(search, new LayoutParams(dp(56), dp(48)));
        host.styleSearch(search);
        emojiTab = tool("Emoji", "Emoji");
        emojiTab.setOnClickListener(v -> show(ComposerPanelState.Tab.EMOJI));
        top.addView(emojiTab, new LayoutParams(0, dp(48), 1));
        stickerTab = tool("Stickers", "Stickers");
        stickerTab.setOnClickListener(v -> show(ComposerPanelState.Tab.STICKERS));
        top.addView(stickerTab, new LayoutParams(0, dp(48), 1));
        gifKey = tool("GIF", "GIF");
        gifKey.setOnClickListener(v -> keys.gifs());
        top.addView(gifKey, new LayoutParams(0, dp(48), 1));
        delete = tool("\u232B", "Delete");
        delete.setOnClickListener(v -> keys.delete());
        top.addView(delete, new LayoutParams(dp(56), dp(48)));
        addView(top, new LayoutParams(-1, -2));

        emojiPage = new LinearLayout(context);
        emojiPage.setOrientation(VERTICAL);
        HorizontalScrollView scroller = new HorizontalScrollView(context);
        scroller.setHorizontalScrollBarEnabled(false);
        categories = new LinearLayout(context);
        categories.addView(category("\uD83D\uDD58", "Recently used", -1));
        for (int i = 0; i < EmojiCatalog.NAMES.length; i++)
            categories.addView(category(EmojiCatalog.ICONS[i], EmojiCatalog.NAMES[i], i));
        scroller.addView(categories);
        emojiPage.addView(scroller, new LayoutParams(-1, -2));
        empty = note();
        emojiPage.addView(empty, new LayoutParams(-1, -2));
        grid = new GridView(context);
        grid.setColumnWidth(dp(48));
        grid.setNumColumns(GridView.AUTO_FIT);
        grid.setStretchMode(GridView.STRETCH_COLUMN_WIDTH);
        grid.setPadding(dp(8), dp(4), dp(8), dp(4));
        grid.setAdapter(new BaseAdapter() {
            @Override public int getCount() { return shown.length; }
            @Override public Object getItem(int i) { return shown[i]; }
            @Override public long getItemId(int i) { return i; }
            @Override public View getView(int i, View recycled, ViewGroup parent) {
                return cell(shown[i], (TextView) recycled);
            }
        });
        emojiPage.addView(grid, new LayoutParams(-1, 0, 1));
        addView(emojiPage, new LayoutParams(-1, 0, 1));

        stickerPage = new LinearLayout(context);
        stickerPage.setOrientation(VERTICAL);
        addView(stickerPage, new LayoutParams(-1, 0, 1));
        showCategory();
    }

    private TextView cell(String emoji, TextView recycled) {
        TextView cell = recycled != null ? recycled : new TextView(getContext()) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        cell.setTextSize(26);
        // Emoji take the text color's opacity, and the theme's own is half see-through.
        cell.setTextColor(palette.ink);
        cell.setGravity(Gravity.CENTER);
        cell.setMinHeight(dp(48));
        cell.setText(emoji);
        boolean tones = EmojiSearch.hasVariants(emoji);
        cell.setContentDescription(emoji + (tones ? ". Hold for skin tones" : ""));
        cell.setOnClickListener(v -> choose(emoji));
        cell.setOnLongClickListener(!tones ? null : v -> {
            host.tones(EmojiSearch.variants(emoji), picked -> {
                if (state.open()) choose(picked);
            });
            return true;
        });
        cell.setLongClickable(tones);
        return cell;
    }

    /** One emoji into the box. The panel stays, and the grid keeps its order so that cells stay put. */
    private void choose(String emoji) {
        keys.insert(emoji);
        host.used(emoji);
    }

    private TextView category(String symbol, String name, int index) {
        TextView tab = tool(symbol, name);
        tab.setTextSize(20);
        tab.setTag(index);
        tab.setLayoutParams(new LayoutParams(dp(48), dp(48)));
        tab.setOnClickListener(v -> {
            pickCategory(index);
            showCategory();
        });
        return tab;
    }

    private void pickCategory(int index) {
        category = index;
        if (emojiPage != null) showCategory();
    }

    private void showCategory() {
        List<String> recent = category < 0 ? host.recents() : Collections.<String>emptyList();
        shown = category < 0 ? recent.toArray(new String[0]) : EmojiCatalog.category(category);
        empty.setText(shown.length == 0 ? "Emoji you use appear here." : "");
        empty.setVisibility(shown.length == 0 ? View.VISIBLE : View.GONE);
        for (int i = 0; i < categories.getChildCount(); i++) {
            TextView tab = (TextView) categories.getChildAt(i);
            tab.setBackgroundColor(Integer.valueOf(category).equals(tab.getTag()) ? palette.surface : 0);
        }
        // Back to the top. After a touch, a changed adapter keeps the old place whatever selection is asked for.
        grid.setAdapter(grid.getAdapter());
    }

    private void mark(TextView tab, boolean selected) {
        tab.setTextColor(selected ? palette.ink : palette.muted);
        tab.setBackgroundColor(selected ? palette.surface : 0);
        tab.setSelected(selected);
    }

    private TextView note() {
        TextView note = new TextView(getContext());
        note.setTextSize(14);
        note.setTextColor(palette.muted);
        note.setGravity(Gravity.CENTER);
        note.setPadding(dp(16), dp(12), dp(16), dp(12));
        return note;
    }

    private TextView tool(String text, String description) {
        TextView button = new TextView(getContext()) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        button.setText(text);
        button.setContentDescription(description);
        button.setTextSize(16);
        button.setTextColor(palette.ink);
        button.setGravity(Gravity.CENTER);
        button.setFocusable(true);
        return button;
    }

    private int dp(int value) { return Math.round(value * density); }
}
