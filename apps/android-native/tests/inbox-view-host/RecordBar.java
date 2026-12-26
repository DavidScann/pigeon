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

    static final int DONE = 0, SENT = 1, DELETED = 2;
    final Control control;
    private final android.view.View under;
    int ending;
    /** "", "held", "locked" or "review". */
    String shows = "", clock = "";
    boolean leaving, playing;
    float up;
    int heard;

    RecordBar(Context context, Palette palette, float density, android.view.View under, Control control) {
        super(context);
        this.under = under;
        this.control = control;
        setVisibility(GONE);
    }

    void color(int value, int still) {}
    boolean showing() { return !shows.isEmpty(); }
    void held(float x, float y) { shows = "held"; under.setAlpha(0); setVisibility(VISIBLE); }
    void locked(float x) { shows = "locked"; leaving = false; under.setAlpha(0); setVisibility(VISIBLE); }
    void slid(float away, float up, boolean leaving) { this.leaving = leaving; this.up = up; }
    void heard(float level, String clock) { heard++; this.clock = clock; }
    void clock(String text) { clock = text; }
    void review(byte[] heights, String length) { shows = "review"; clock = length; setVisibility(VISIBLE); }
    void playing(boolean on, float part, String clock) { playing = on; this.clock = clock; }
    void locked(android.view.View from) { locked(0); }
    void ends(int how) { ending = how; }
    void hide() { shows = ""; under.setAlpha(1); setVisibility(GONE); }
}
