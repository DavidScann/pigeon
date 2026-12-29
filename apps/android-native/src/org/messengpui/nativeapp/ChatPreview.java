package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.text.TextUtils;
import android.view.GestureDetector;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.util.List;
import java.util.function.Consumer;
import java.util.function.Function;

/**
 * What a long press on a chat in the list opens: the list dimmed, a card with the chat's newest messages, and a
 * menu of what can be done with the chat. It only shows what is saved: nothing here tells the other side that
 * anything was read. {@link NativeInboxView} fills the card and lets go of it when this closes.
 */
final class ChatPreview extends ViewGroup {
    interface Listener {
        /** A tap outside, or a window of another size. */
        void close();
        /** A tap on the card. */
        void open();
        void choose(ChatDetails.Item item);
    }

    /** What a chat can be asked to do, with how each choice is drawn and what a press of it does. */
    static final class Menu {
        final String name;
        final List<ChatDetails.Item> items;
        final Function<ChatDetails.Item, Drawable> icon;
        final Consumer<ChatDetails.Item> choose;

        Menu(String name, List<ChatDetails.Item> items, Function<ChatDetails.Item, Drawable> icon,
                Consumer<ChatDetails.Item> choose) {
            this.name = name;
            this.items = items;
            this.icon = icon;
            this.choose = choose;
        }
    }

    static final String EMPTY = "No messages yet", TITLE = "Chat options";
    /** {@link Palette#dimmed} is the background under this. */
    private static final int SCRIM = 0x99000000;
    private static final int MARGIN = 16, GAP = 12, CARD_MOST = 560, MENU_MOST = 296, MENU_LEAST = 168;

    private final float density;
    private final View safe;
    private final Listener listener;
    private final View scrim;
    private final FrameLayout card;
    private final LinearLayout menu;
    /** Left, top, width and height of the card, then of the menu. */
    private final int[] places = new int[8];

    /**
     * @param safe the screen under this one, whose padding is what the system bars and the cutout take
     * @param chat the newest messages, or null where none is saved
     */
    ChatPreview(Context context, Palette palette, float density, View safe, View chat, Menu offered, Listener listener) {
        super(context);
        this.density = density;
        this.safe = safe;
        this.listener = listener;
        setFocusable(true);
        setFocusableInTouchMode(true);
        String name = offered.name.isEmpty() ? TITLE : offered.name;
        if (android.os.Build.VERSION.SDK_INT >= 28) setAccessibilityPaneTitle(name);
        scrim = new View(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        scrim.setBackgroundColor(SCRIM);
        scrim.setContentDescription(MessageOverlay.CLOSE);
        scrim.setOnClickListener(view -> listener.close());
        addView(scrim, new LayoutParams(-1, -1));

        card = new Card(context, chat);
        card.setBackground(rounded(palette.background, 24));
        card.setClipToOutline(true);
        if (palette.dark) {
            // A dark card on a dark shade casts no shadow to be told apart by.
            GradientDrawable edge = rounded(0, 24);
            edge.setStroke(Math.max(1, dp(1)), palette.divider);
            card.setForeground(edge);
        }
        card.setElevation(dp(8));
        card.setFocusable(true);
        card.setContentDescription("Open chat" + (offered.name.isEmpty() ? "" : " with " + offered.name));
        card.setOnClickListener(view -> listener.open());
        if (chat != null) {
            chat.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
            card.addView(chat, new FrameLayout.LayoutParams(-1, -1));
        } else {
            TextView none = new TextView(context);
            none.setText(EMPTY);
            none.setTextSize(16);
            none.setTextColor(palette.muted);
            none.setGravity(Gravity.CENTER);
            card.addView(none, new FrameLayout.LayoutParams(-1, -1));
        }
        addView(card, new LayoutParams(0, 0));

        menu = new LinearLayout(context) {
            // Takes a tap between its rows, so it does not close what is open.
            @Override public boolean onTouchEvent(MotionEvent event) { return true; }
        };
        menu.setOrientation(LinearLayout.VERTICAL);
        menu.setBackground(rounded(MessageOverlay.raised(palette), 20));
        menu.setClipToOutline(true);
        menu.setElevation(dp(8));
        TextView title = new TextView(context);
        title.setText(name);
        title.setTextSize(14);
        title.setTextColor(palette.secondary);
        title.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        title.setMaxLines(1);
        title.setEllipsize(TextUtils.TruncateAt.END);
        title.setPadding(dp(16), dp(14), dp(16), dp(10));
        menu.addView(title, new LinearLayout.LayoutParams(-1, -2));
        View line = new View(context);
        line.setBackgroundColor(palette.divider);
        menu.addView(line, new LinearLayout.LayoutParams(-1, Math.max(1, dp(0.5f))));
        LinearLayout rows = new LinearLayout(context);
        rows.setOrientation(LinearLayout.VERTICAL);
        rows.setPadding(0, dp(4), 0, dp(4));
        for (ChatDetails.Item item : offered.items) rows.addView(row(context, palette, item, offered.icon),
                new LinearLayout.LayoutParams(-1, -2));
        ScrollView scroll = new ScrollView(context);
        scroll.addView(rows, new LayoutParams(-1, -2));
        menu.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        addView(menu, new LayoutParams(0, 0));
    }

    private View row(Context context, Palette palette, ChatDetails.Item item, Function<ChatDetails.Item, Drawable> icon) {
        int color = item.danger ? palette.danger : palette.ink;
        TextView row = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        row.setText(item.label);
        row.setTextSize(16);
        row.setTextColor(color);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setMinHeight(dp(48));
        row.setPadding(dp(16), dp(6), dp(12), dp(6));
        row.setCompoundDrawablePadding(dp(12));
        Drawable drawn = icon.apply(item);
        if (drawn != null) {
            // The drawing fills half of its square.
            drawn.setBounds(0, 0, dp(40), dp(40));
            row.setCompoundDrawablePadding(dp(2));
            row.setPadding(dp(16), dp(4), dp(6), dp(4));
            row.setCompoundDrawablesRelative(null, null, drawn, null);
        }
        row.setFocusable(true);
        ScreenParts.touchable(row);
        row.setOnClickListener(view -> listener.choose(item));
        return row;
    }

    /** The parts a motion moves: the shade, the card and the menu. */
    void come(NativeInboxView.Features features) { features.preview(scrim, card, menu); }

    private GradientDrawable rounded(int color, int radius) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(color);
        shape.setCornerRadius(dp(radius));
        return shape;
    }

    /** The messages can be scrolled and do nothing else: a tap anywhere on them opens the chat. */
    private static final class Card extends FrameLayout {
        private final View chat;
        private final GestureDetector taps;

        Card(Context context, View chat) {
            super(context);
            this.chat = chat;
            taps = new GestureDetector(context, new GestureDetector.SimpleOnGestureListener() {
                @Override public boolean onSingleTapUp(MotionEvent event) { return performClick(); }
            });
        }

        @Override public boolean onInterceptTouchEvent(MotionEvent event) { return true; }

        @Override public boolean onTouchEvent(MotionEvent event) {
            if (chat != null) chat.onTouchEvent(event);
            taps.onTouchEvent(event);
            return true;
        }
    }

    /**
     * Where the card and the menu go in a window: one over the other, or side by side in a wide one.
     *
     * @param natural how tall the menu is with all of its rows
     */
    static void place(int[] into, int left, int top, int right, int bottom, float density, int natural, boolean rtl) {
        int margin = Math.round(MARGIN * density), gap = Math.round(GAP * density);
        int x = left + margin, y = top + margin, width = Math.max(0, right - margin - x), height = Math.max(0, bottom - margin - y);
        int cardMost = Math.round(CARD_MOST * density), menuMost = Math.round(MENU_MOST * density);
        int cardWidth, cardHeight, menuWidth, menuHeight, menuX, menuY;
        if (width > height) {
            menuWidth = Math.min(menuMost, (width - gap) * 45 / 100);
            cardWidth = Math.max(0, Math.min(cardMost, width - gap - menuWidth));
            cardHeight = height;
            menuHeight = Math.min(natural, height);
            menuX = x + cardWidth + gap;
            menuY = y;
        } else {
            menuWidth = Math.min(menuMost, width);
            cardWidth = Math.min(cardMost, width);
            menuHeight = Math.min(natural, Math.max(Math.round(MENU_LEAST * density), height * 2 / 5));
            menuHeight = Math.min(menuHeight, height);
            cardHeight = Math.max(0, height - gap - menuHeight);
            menuX = x;
            menuY = y + cardHeight + gap;
        }
        int cardX = x;
        if (rtl) {
            cardX = left + right - x - cardWidth;
            menuX = left + right - menuX - menuWidth;
        }
        int[] made = {cardX, y, cardWidth, cardHeight, menuX, menuY, menuWidth, menuHeight};
        System.arraycopy(made, 0, into, 0, made.length);
    }

    @Override protected void onMeasure(int widthSpec, int heightSpec) {
        int width = MeasureSpec.getSize(widthSpec), height = MeasureSpec.getSize(heightSpec);
        setMeasuredDimension(width, height);
        scrim.measure(exactly(width), exactly(height));
        // The rows ask for no height of their own beside the title, so they are measured by themselves.
        int most = Math.round(MENU_MOST * density), natural = 0;
        for (int i = 0; i < menu.getChildCount(); i++) {
            View part = menu.getChildAt(i);
            LinearLayout.LayoutParams own = (LinearLayout.LayoutParams) part.getLayoutParams();
            if (own.height > 0) natural += own.height;
            else {
                part.measure(exactly(Math.min(most, width)), MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED));
                natural += part.getMeasuredHeight();
            }
        }
        place(places, safe.getPaddingLeft(), safe.getPaddingTop(), width - safe.getPaddingRight(),
                height - safe.getPaddingBottom(), density, natural, getLayoutDirection() == LAYOUT_DIRECTION_RTL);
        card.measure(exactly(places[2]), exactly(places[3]));
        menu.measure(exactly(places[6]), exactly(places[7]));
    }

    private static int exactly(int size) { return MeasureSpec.makeMeasureSpec(size, MeasureSpec.EXACTLY); }

    @Override protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
        scrim.layout(0, 0, right - left, bottom - top);
        card.layout(places[0], places[1], places[0] + places[2], places[1] + places[3]);
        menu.layout(places[4], places[5], places[4] + places[6], places[5] + places[7]);
    }

    /** A turned or resized window has other places for everything. */
    @Override protected void onSizeChanged(int width, int height, int oldWidth, int oldHeight) {
        super.onSizeChanged(width, height, oldWidth, oldHeight);
        if (oldWidth != 0 && width != oldWidth) post(listener::close);
    }

    private int dp(float value) { return Math.round(value * density); }
}
