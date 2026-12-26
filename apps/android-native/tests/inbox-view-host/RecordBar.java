package org.messengpui.nativeapp;

import android.content.Context;
import android.widget.LinearLayout;

/** Stands in for the drawn bar: keeps what it was told to show, and presses its buttons. */
final class RecordBar extends LinearLayout {
    interface Control {
        void discard();
        void stop();
        void play();
        void send();
    }

    final Control control;
    /** "", "held", "locked" or "review". */
    String shows = "", clock = "";
    boolean leaving, playing;
    float up;
    int heard;

    RecordBar(Context context, Palette palette, float density, Control control) {
        super(context);
        this.control = control;
        setVisibility(GONE);
    }

    void color(int value, int still) {}
    boolean showing() { return !shows.isEmpty(); }
    void held(float x, float y) { shows = "held"; setVisibility(VISIBLE); }
    void locked() { shows = "locked"; leaving = false; setVisibility(VISIBLE); }
    void slid(float away, float up, boolean leaving) { this.leaving = leaving; this.up = up; }
    void heard(float level, String clock) { heard++; this.clock = clock; }
    void clock(String text) { clock = text; }
    void review(byte[] heights, String length) { shows = "review"; clock = length; setVisibility(VISIBLE); }
    void playing(boolean on, float part, String clock) { playing = on; this.clock = clock; }
    void hide() { shows = ""; setVisibility(GONE); }
}
