package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Color;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;

/**
 * At the end of a chat's row, when its newest message is ours: a circle with a check once sent, filled once
 * delivered, or small pictures of those who read it. It says nothing to TalkBack; the row says {@link #said}.
 */
final class ReachSign extends LinearLayout {
    /** Puts a reader's picture into the view; a null ID lets go of it. */
    interface Faces { void reader(TextView view, String id, String name, String thread); }

    static final int FACE_DP = 16;
    private static final int MOST = 3;
    private final StateMark mark;
    private final TextView[] faces = new TextView[MOST];
    private final Palette palette;
    private final Faces pictures;

    ReachSign(Context context, Palette palette, float density, Faces pictures) {
        super(context);
        this.palette = palette;
        this.pictures = pictures;
        setGravity(Gravity.CENTER_VERTICAL);
        setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
        mark = new StateMark(context);
        int size = Math.round(FACE_DP * density);
        addView(mark, new LayoutParams(size, size));
        for (int i = 0; i < MOST; i++) {
            TextView face = faces[i] = new TextView(context);
            face.setGravity(Gravity.CENTER);
            face.setTextSize(TypedValue.COMPLEX_UNIT_DIP, 9);
            face.setTextColor(Color.WHITE);
            face.setIncludeFontPadding(false);
            face.setVisibility(GONE);
            LayoutParams place = new LayoutParams(size, size);
            if (i > 0) place.setMarginStart(Math.round(2 * density));
            addView(face, place);
        }
        setVisibility(GONE);
    }

    /** Null where there is nothing to say: the newest message is not ours, or was unsent. */
    static String said(NativeInbox.Message row, boolean own) {
        if (!own || row.unsent) return null;
        return row.readers != null ? "Seen" : row.delivered ? "Delivered" : "Sent";
    }

    void show(NativeInbox.Message row, boolean own) {
        boolean shown = said(row, own) != null;
        setVisibility(shown ? View.VISIBLE : View.GONE);
        String[] who = shown ? row.readers : null;
        mark.setVisibility(who == null ? View.VISIBLE : View.GONE);
        if (shown && who == null)
            mark.show(row.delivered ? StateMark.DELIVERED : StateMark.SENT, palette.subtle, palette.background);
        for (int i = 0; i < MOST; i++) {
            boolean there = who != null && 2 * i + 1 < who.length;
            if (!there && faces[i].getVisibility() == View.GONE) continue;
            faces[i].setVisibility(there ? View.VISIBLE : View.GONE);
            pictures.reader(faces[i], there ? who[2 * i] : null, there ? who[2 * i + 1] : null, row.threadId);
        }
    }
}
