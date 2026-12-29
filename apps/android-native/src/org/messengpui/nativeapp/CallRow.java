package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Outline;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewOutlineProvider;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/** The people in the call of a group, side by side: a round picture over a name, marked where muted. Many are scrolled through. */
final class CallRow extends HorizontalScrollView {
    private static final int WIDE_DP = 80, FACE_DP = 48, MARK_DP = 20, ENTER_MS = 150;

    private final LinearLayout all;
    private final Map<String, Person> shown = new HashMap<>();

    CallRow(Context context) {
        super(context);
        setHorizontalScrollBarEnabled(false);
        // That there are more is seen at the edge.
        setHorizontalFadingEdgeEnabled(true);
        setFadingEdgeLength(dp(32));
        setFillViewport(true); // A few stand in the middle.
        all = new LinearLayout(context);
        all.setGravity(Gravity.CENTER_HORIZONTAL);
        // Kept free while nobody is there, so that what is above does not jump when someone comes.
        all.setMinimumHeight(dp(FACE_DP + 32));
        addView(all, new LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
    }

    /** Who stays keeps their place, and what a screen reader is on. Who comes fades in. */
    void show(List<CallParty.Guest> guests, Map<String, Bitmap> faces) {
        Set<String> here = new HashSet<>();
        for (CallParty.Guest guest : guests) here.add(guest.id);
        for (java.util.Iterator<Map.Entry<String, Person>> each = shown.entrySet().iterator(); each.hasNext(); ) {
            Map.Entry<String, Person> one = each.next();
            if (here.contains(one.getKey())) continue;
            all.removeView(one.getValue().column);
            each.remove();
        }
        for (int i = 0; i < guests.size(); i++) {
            CallParty.Guest guest = guests.get(i);
            Person person = shown.get(guest.id);
            if (person == null) {
                shown.put(guest.id, person = new Person(getContext()));
                person.column.setAlpha(0);
                person.column.animate().alpha(1).setDuration(ENTER_MS);
            }
            if (all.getChildAt(i) != person.column) {
                all.removeView(person.column);
                all.addView(person.column, i, new LinearLayout.LayoutParams(dp(WIDE_DP), ViewGroup.LayoutParams.WRAP_CONTENT));
            }
            person.show(guest, faces.get(guest.id));
        }
    }

    private final class Person {
        final LinearLayout column;
        private final ImageView face, mark;
        private final TextView name;

        Person(Context context) {
            column = new LinearLayout(context);
            column.setOrientation(LinearLayout.VERTICAL);
            column.setGravity(Gravity.CENTER_HORIZONTAL);
            column.setFocusable(true); // Read out as one.
            FrameLayout round = new FrameLayout(context);
            face = new ImageView(context);
            face.setScaleType(ImageView.ScaleType.CENTER_CROP);
            face.setOutlineProvider(new ViewOutlineProvider() {
                @Override public void getOutline(View view, Outline outline) { outline.setOval(0, 0, view.getWidth(), view.getHeight()); }
            });
            face.setClipToOutline(true);
            round.addView(face, new FrameLayout.LayoutParams(dp(FACE_DP), dp(FACE_DP), Gravity.CENTER));
            mark = new ImageView(context);
            GradientDrawable dark = new GradientDrawable();
            dark.setShape(GradientDrawable.OVAL);
            dark.setColor(0xb0000000);
            mark.setBackground(dark);
            mark.setImageDrawable(ChatHeaderIcon.drawable(ChatHeaderIcon.Icon.MIC_OFF, 0xffffffff));
            mark.setPadding(dp(2), dp(2), dp(2), dp(2));
            round.addView(mark, new FrameLayout.LayoutParams(dp(MARK_DP), dp(MARK_DP), Gravity.BOTTOM | Gravity.END));
            column.addView(round, new LinearLayout.LayoutParams(dp(FACE_DP + 8), dp(FACE_DP + 8)));
            name = new TextView(context);
            name.setTextSize(13);
            name.setTextColor(0xffffffff);
            name.setGravity(Gravity.CENTER);
            name.setSingleLine();
            name.setEllipsize(android.text.TextUtils.TruncateAt.END);
            name.setPadding(dp(4), dp(4), dp(4), 0);
            name.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
            column.addView(name, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        }

        /** @param picture theirs, or null for their initial */
        void show(CallParty.Guest guest, Bitmap picture) {
            if (picture != null) face.setImageBitmap(picture);
            else face.setImageDrawable(new InitialDrawable(NativeInboxAdapter.avatarColor(guest.id), NativeInboxAdapter.initial(guest.name)));
            name.setText(guest.name);
            mark.setVisibility(guest.muted ? VISIBLE : GONE);
            column.setContentDescription(guest.muted ? guest.name + ", muted" : guest.name);
        }
    }

    private int dp(int value) { return Math.round(value * getResources().getDisplayMetrics().density); }
}
