package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Color;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.view.View;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.function.BiFunction;
import java.util.function.Consumer;

/** The bar under the chat list: an icon over a word for each tab, with a number when something waits. */
final class MainTabs {
    final LinearLayout view;
    private final Palette palette;
    private final BiFunction<TabRules.Tab, Integer, Drawable> icons;
    private final LinearLayout[] tabs = new LinearLayout[2];
    private final View[] pictures = new View[2];
    private final TextView[] words = new TextView[2], badges = new TextView[2];
    private final int[] counts = new int[2];
    private TabRules.Tab chosen;

    /** @param icons draws a tab's icon in a color; may give null */
    MainTabs(Context context, Palette palette, BiFunction<TabRules.Tab, Integer, Drawable> icons,
            Consumer<TabRules.Tab> pressed) {
        this.palette = palette;
        this.icons = icons;
        view = new LinearLayout(context);
        view.setOrientation(LinearLayout.VERTICAL);
        View line = new View(context);
        line.setBackgroundColor(palette.divider);
        view.addView(line, new LinearLayout.LayoutParams(-1, Math.max(1, ScreenParts.dp(context, 1))));
        LinearLayout row = new LinearLayout(context);
        view.addView(row, new LinearLayout.LayoutParams(-1, -2));
        for (TabRules.Tab tab : TabRules.Tab.values()) {
            int at = tab.ordinal();
            LinearLayout one = new LinearLayout(context) {
                @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
            };
            one.setOrientation(LinearLayout.VERTICAL);
            one.setGravity(Gravity.CENTER);
            one.setMinimumHeight(ScreenParts.dp(context, 56));
            one.setPadding(0, ScreenParts.dp(context, 4), 0, ScreenParts.dp(context, 4));
            one.setFocusable(true);
            ScreenParts.touchable(one);
            one.setOnClickListener(v -> pressed.accept(tab));

            FrameLayout top = new FrameLayout(context);
            pictures[at] = new View(context);
            top.addView(pictures[at], new FrameLayout.LayoutParams(ScreenParts.dp(context, 28),
                    ScreenParts.dp(context, 28), Gravity.CENTER));
            TextView badge = ScreenParts.text(context, "", 11, Color.WHITE);
            ScreenParts.inCenter(badge);
            badge.setMinWidth(ScreenParts.dp(context, 16));
            badge.setPadding(ScreenParts.dp(context, 4), 0, ScreenParts.dp(context, 4), 0);
            GradientDrawable pill = new GradientDrawable();
            // Dark red under white in both looks; the dark palette's danger color is too light for it.
            pill.setColor(Palette.LIGHT.danger);
            pill.setCornerRadius(ScreenParts.dp(context, 16));
            badge.setBackground(pill);
            badge.setVisibility(View.GONE);
            badge.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            badges[at] = badge;
            top.addView(badge, new FrameLayout.LayoutParams(-2, -2, Gravity.TOP | Gravity.END));
            one.addView(top, new LinearLayout.LayoutParams(ScreenParts.dp(context, 56), -2));

            words[at] = ScreenParts.text(context, tab.title, 12, palette.muted);
            ScreenParts.inCenter(words[at]);
            words[at].setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            one.addView(words[at], new LinearLayout.LayoutParams(-1, -2));
            tabs[at] = one;
            row.addView(one, new LinearLayout.LayoutParams(0, -2, 1));
            count(tab, 0);
        }
        choose(TabRules.Tab.CHATS);
    }

    void choose(TabRules.Tab next) {
        if (next == chosen) return;
        chosen = next;
        for (TabRules.Tab tab : TabRules.Tab.values()) {
            int at = tab.ordinal();
            int color = tab == next ? palette.link : palette.muted;
            tabs[at].setSelected(tab == next);
            words[at].setTextColor(color);
            pictures[at].setBackground(icons.apply(tab, color));
        }
    }

    void count(TabRules.Tab tab, int count) {
        int at = tab.ordinal();
        counts[at] = count;
        String shown = TabRules.badge(count);
        badges[at].setText(shown);
        badges[at].setVisibility(shown.isEmpty() ? View.GONE : View.VISIBLE);
        tabs[at].setContentDescription(TabRules.spoken(tab, count));
    }
}
