package org.messengpui.nativeapp;

import android.app.Activity;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.PopupWindow;
import android.widget.TextView;
import java.util.function.Consumer;

/** The skin tones of an emoji in a row over it, as Messenger offers them. */
final class TonePopup {
    private static final int CELL_DP = 48;

    private TonePopup() {}

    static PopupWindow show(Activity activity, View anchor, String[] choices, Palette palette, Consumer<String> chosen) {
        int cell = ScreenParts.dp(activity, CELL_DP), edge = ScreenParts.dp(activity, 8);
        LinearLayout row = new LinearLayout(activity);
        GradientDrawable ground = new GradientDrawable();
        ground.setColor(palette.surface);
        ground.setCornerRadius(cell / 2f);
        row.setBackground(ground);
        PopupWindow window = new PopupWindow(row, choices.length * cell, cell, true);
        for (int i = 0; i < choices.length; i++) {
            String choice = choices[i];
            TextView one = new TextView(activity) {
                @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
            };
            one.setText(choice);
            one.setTextSize(26);
            one.setTextColor(palette.ink);
            one.setGravity(Gravity.CENTER);
            one.setIncludeFontPadding(false);
            one.setContentDescription(choice + ". " + EmojiSearch.TONES[i]);
            PressMark.round(one, palette);
            one.setOnClickListener(view -> {
                window.dismiss();
                chosen.accept(choice);
            });
            row.addView(one, new LinearLayout.LayoutParams(cell, cell));
        }
        window.setElevation(edge);
        window.setOutsideTouchable(true);
        int[] at = new int[2];
        anchor.getLocationInWindow(at);
        int most = anchor.getRootView().getWidth() - edge - choices.length * cell;
        int left = Math.max(edge, Math.min(most, at[0] + (anchor.getWidth() - choices.length * cell) / 2));
        window.showAtLocation(anchor, Gravity.TOP | Gravity.LEFT, left, Math.max(0, at[1] - cell - edge / 2));
        return window;
    }
}
