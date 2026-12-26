package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.res.ColorStateList;
import android.view.Gravity;
import android.view.View;
import android.widget.FrameLayout;
import android.widget.ProgressBar;
import android.widget.TextView;

/** What a song is doing: play, pause, or a turning ring while it is still coming. */
final class SongMark extends FrameLayout {
    private final TextView glyph;
    private final ProgressBar ring;

    SongMark(Activity activity, Palette palette, int size) {
        super(activity);
        glyph = ScreenParts.text(activity, "♪", size, palette.link);
        ScreenParts.inCenter(glyph);
        glyph.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        addView(glyph, new LayoutParams(-1, -1));
        ring = new ProgressBar(activity);
        ring.setIndeterminateTintList(ColorStateList.valueOf(palette.link));
        ring.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        int wide = ScreenParts.dp(activity, size);
        addView(ring, new LayoutParams(wide, wide, Gravity.CENTER));
        ring.setVisibility(GONE);
    }

    void show(int state) {
        ring.setVisibility(state == NoteSong.LOADING ? VISIBLE : GONE);
        glyph.setText(state == NoteSong.PLAYING ? "❚❚" : "▶");
        glyph.setVisibility(state == NoteSong.LOADING ? GONE : VISIBLE);
    }

    static String says(int state) {
        return state == NoteSong.LOADING ? "Loading" : state == NoteSong.PLAYING ? "Pause" : "Play";
    }
}
