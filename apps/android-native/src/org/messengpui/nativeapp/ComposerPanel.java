package org.messengpui.nativeapp;

import android.content.Context;
import android.animation.ValueAnimator;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.InsetDrawable;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.List;
import java.util.function.Consumer;

/**
 * The emoji and sticker panel under the composer, in the keyboard's place. {@link ComposerPanelState} decides
 * whether it is open and how tall it is; this view draws it. The search key, the tabs in a capsule and the keys of
 * the page along the bottom stand where Messenger has them.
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
        /** Offers the skin tones of one emoji over its {@code cell} and hands back the one picked. */
        void tones(View cell, String[] choices, Consumer<String> chosen);
        /** Marks a key or an emoji while it is pressed. */
        default void press(View key) {}
        /** Has the page of another tab come in. */
        default void appear(View page) {}
        /**
         * Fills {@code into} with the stickers or the GIFs that can go into this chat. Returns what stops the
         * loading and lets go of the pictures.
         */
        Runnable media(ComposerPanelState.Tab tab, String thread, NativeSendBar bar, long generation, LinearLayout into);
    }

    /** What the panel asks of the composer above it. */
    interface Keys {
        void insert(String emoji);
        /** One press of the keyboard's delete key in the box. */
        void delete();
        void search();
        /** The panel opened, changed tab or closed. */
        void changed();
    }

    private final ComposerPanelState state = new ComposerPanelState();
    private final Host host;
    private final Keys keys;
    private final Palette palette;
    private final float density;
    /** How far the panel is from where it rests, in px, while its handle is moved. */
    private int pull;
    private float grabbed;
    private ValueAnimator glide;
    private PanelKey emojiTab, stickerTab, gifTab;
    private EmojiGrid emojiPage;
    /** The stickers or the GIFs. */
    private LinearLayout mediaPage;
    private Runnable closeMedia;
    /** What the media page was filled for, so that it is filled again when that changes. */
    private String mediaFor;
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
        boolean fresh = !state.open();
        state.show(tab);
        removeCallbacks(waited);
        build();
        // Only now: the list keeps its order while it is used, so that the cells stay put.
        if (fresh) emojiPage.recents(EmojiGlyphs.only(host.recents()));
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
        int low = low(), most = ComposerPanelState.most(host.screenHeight(), low, landscape);
        int target = Math.max(0, Math.min(most, (state.tall() ? most : low) + pull));
        super.onMeasure(width, MeasureSpec.makeMeasureSpec(state.height(target, host.keyboard(this)), MeasureSpec.EXACTLY));
    }

    private int low() {
        return ComposerPanelState.target(host.remembered(host.landscape()), host.screenHeight(), host.landscape(), density);
    }

    /** Follows a finger on the handle, and goes on to where the panel rests when it is let go. */
    private boolean drag(View handle, MotionEvent event) {
        int low = low(), most = ComposerPanelState.most(host.screenHeight(), low, host.landscape());
        int action = event.getActionMasked();
        if (action == MotionEvent.ACTION_DOWN) {
            if (glide != null) glide.cancel();
            pull = 0;
            grabbed = event.getRawY();
        } else if (action == MotionEvent.ACTION_MOVE) {
            pull = Math.round(grabbed - event.getRawY());
            requestLayout();
        } else if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
            int px = Math.min(most, (state.tall() ? most : low) + pull);
            if (action == MotionEvent.ACTION_UP && Math.abs(pull) < dp(8)) {
                pull = 0;
                handle.performClick();
            } else rest(action == MotionEvent.ACTION_CANCEL ? state.tall() ? ComposerPanelState.Rest.TALL
                    : ComposerPanelState.Rest.LOW : ComposerPanelState.rest(px, low, most, state.tall()), px);
        }
        return true;
    }

    private void rest(ComposerPanelState.Rest rest, int px) {
        if (rest == ComposerPanelState.Rest.CLOSED) {
            close();
            return;
        }
        int low = low(), most = ComposerPanelState.most(host.screenHeight(), low, host.landscape());
        state.tall(rest == ComposerPanelState.Rest.TALL);
        pull = px - (state.tall() ? most : low);
        glide = ValueAnimator.ofFloat(pull, 0);
        glide.setDuration(180);
        glide.addUpdateListener(step -> {
            pull = Math.round((Float) step.getAnimatedValue());
            requestLayout();
        });
        glide.start();
        requestLayout();
    }

    /** What was picked went to the chat, which has to be seen again. */
    void lower() {
        if (state.tall()) rest(ComposerPanelState.Rest.LOW, ComposerPanelState.most(host.screenHeight(), low(), host.landscape()));
    }

    /** Draws the state: what is on show, what is let go, and what the composer is told. */
    private void sync() {
        if (state.open()) {
            build();
            boolean emoji = state.tab() == ComposerPanelState.Tab.EMOJI;
            emojiTab.select(emoji);
            stickerTab.select(state.tab() == ComposerPanelState.Tab.STICKERS);
            gifTab.select(state.tab() == ComposerPanelState.Tab.GIFS);
            View page = emoji ? emojiPage : mediaPage;
            if (getVisibility() == View.VISIBLE && page.getVisibility() != View.VISIBLE) host.appear(page);
            emojiPage.setVisibility(emoji ? View.VISIBLE : View.GONE);
            mediaPage.setVisibility(emoji ? View.GONE : View.VISIBLE);
            if (emoji) releaseMedia();
            setVisibility(View.VISIBLE);
            requestLayout();
        } else {
            if (glide != null) glide.cancel();
            pull = 0;
            releaseMedia();
            setVisibility(View.GONE);
        }
        keys.changed();
    }

    /** The tab on show, or null while the panel is closed. */
    ComposerPanelState.Tab tab() { return state.open() ? state.tab() : null; }

    /**
     * Fills the sticker or GIF page for this chat and composer generation, or says why it cannot. Nothing is read
     * before its tab is opened, and it is read again when the chat or its route changes.
     */
    void media(String thread, NativeSendBar bar, long generation, String refusal) {
        if (!state.open() || state.tab() == ComposerPanelState.Tab.EMOJI) return;
        String wanted = state.tab() + "\n" + thread + "\n" + generation + "\n" + refusal;
        if (wanted.equals(mediaFor)) return;
        releaseMedia();
        mediaFor = wanted;
        if (refusal == null) closeMedia = host.media(state.tab(), thread, bar, generation, mediaPage);
        else {
            TextView note = note();
            note.setText(refusal);
            mediaPage.addView(note, new LayoutParams(-1, -2));
        }
    }

    private void releaseMedia() {
        if (closeMedia != null) closeMedia.run();
        closeMedia = null;
        mediaFor = null;
        if (mediaPage != null) mediaPage.removeAllViews();
    }

    private void build() {
        if (emojiTab != null) return;
        Context context = getContext();
        LinearLayout top = new LinearLayout(context);
        top.setGravity(Gravity.CENTER_VERTICAL);
        top.setPadding(dp(4), 0, dp(4), dp(4));
        PanelKey search = EmojiGrid.key(context, PanelKey.Icon.SEARCH, "Search", palette, density);
        search.setOnClickListener(v -> keys.search());
        host.press(search);
        top.addView(search, new LayoutParams(dp(48), dp(48)));
        top.addView(new View(context), new LayoutParams(0, 1, 1));
        LinearLayout tabs = new LinearLayout(context);
        GradientDrawable capsule = new GradientDrawable();
        capsule.setColor(palette.surface);
        capsule.setCornerRadius(dp(20));
        tabs.setBackground(new InsetDrawable(capsule, 0, dp(4), 0, dp(4)));
        // The inset would push the keys down as well.
        tabs.setPadding(0, 0, 0, 0);
        emojiTab = tab(tabs, PanelKey.Icon.FACE, "Emoji", () -> show(ComposerPanelState.Tab.EMOJI));
        stickerTab = tab(tabs, PanelKey.Icon.STICKER, "Stickers", () -> show(ComposerPanelState.Tab.STICKERS));
        gifTab = tab(tabs, PanelKey.Icon.GIF, "GIFs", () -> show(ComposerPanelState.Tab.GIFS));
        top.addView(tabs, new LayoutParams(-2, dp(48)));
        top.addView(new View(context), new LayoutParams(0, 1, 1));
        // As wide as the search key, so that the tabs stand in the middle.
        top.addView(new View(context), new LayoutParams(dp(48), 1));
        LinearLayout head = new LinearLayout(context);
        head.setOrientation(VERTICAL);
        View handle = new View(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        GradientDrawable grip = new GradientDrawable();
        grip.setColor(palette.divider);
        grip.setCornerRadius(dp(2));
        handle.setBackground(new InsetDrawable(grip, dp(8), dp(8), dp(8), dp(8)));
        handle.setContentDescription("Drag handle");
        handle.setOnClickListener(v -> rest(state.tall() ? ComposerPanelState.Rest.LOW : ComposerPanelState.Rest.TALL,
                state.tall() ? ComposerPanelState.most(host.screenHeight(), low(), host.landscape()) : low()));
        LayoutParams middle = new LayoutParams(dp(48), dp(20));
        middle.gravity = Gravity.CENTER_HORIZONTAL;
        head.addView(handle, middle);
        head.addView(top, new LayoutParams(-1, -2));
        // The whole strip is the handle, apart from the keys on it.
        head.setOnTouchListener((view, event) -> drag(handle, event));
        handle.setOnTouchListener((view, event) -> drag(handle, event));
        addView(head, new LayoutParams(-1, -2));

        emojiPage = new EmojiGrid(context, palette, density, new EmojiGrid.Listener() {
            @Override public void chosen(String emoji) { choose(emoji); }
            @Override public void tones(View cell, String[] choices) {
                host.tones(cell, choices, picked -> {
                    if (state.open()) choose(picked);
                });
            }
            @Override public void press(View view) { host.press(view); }
        });
        PanelKey delete = EmojiGrid.key(context, PanelKey.Icon.DELETE, "Delete", palette, density);
        host.press(delete);
        delete.setOnClickListener(v -> keys.delete());
        HeldKey.repeat(delete, keys::delete);
        emojiPage.keys.addView(delete, new LayoutParams(0, dp(48), 1));
        addView(emojiPage, new LayoutParams(-1, 0, 1));

        mediaPage = new LinearLayout(context);
        mediaPage.setOrientation(VERTICAL);
        addView(mediaPage, new LayoutParams(-1, 0, 1));
    }

    private PanelKey tab(LinearLayout tabs, PanelKey.Icon icon, String name, Runnable open) {
        PanelKey tab = new PanelKey(getContext(), icon, name, density, palette.muted, palette.ink, palette.background, 56);
        tab.setOnClickListener(v -> open.run());
        tabs.addView(tab, new LayoutParams(dp(64), dp(48)));
        return tab;
    }

    /** One emoji into the box. The panel stays. */
    private void choose(String emoji) {
        keys.insert(emoji);
        host.used(emoji);
    }

    private TextView note() {
        TextView note = new TextView(getContext());
        note.setTextSize(14);
        note.setTextColor(palette.muted);
        note.setGravity(Gravity.CENTER);
        note.setPadding(dp(16), dp(12), dp(16), dp(12));
        return note;
    }

    private int dp(int value) { return Math.round(value * density); }
}
