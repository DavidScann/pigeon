package org.messengpui.nativeapp;

import android.content.res.ColorStateList;
import android.graphics.drawable.RippleDrawable;
import android.view.View;

/** The round shade over a small key while it is pressed. */
final class PressMark {
    private PressMark() {}

    static void round(View view, Palette palette) {
        RippleDrawable shade = new RippleDrawable(ColorStateList.valueOf(palette.ink & 0xffffff | 0x24000000), null, null);
        shade.setRadius(ScreenParts.dp(view.getContext(), 22));
        view.setForeground(shade);
    }
}
