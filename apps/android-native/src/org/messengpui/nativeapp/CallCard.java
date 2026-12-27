package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

/** A call that is over, on the side of whoever made it: what it was, how long it lasted, and a key to call again. */
final class CallCard extends LinearLayout {
    /** How the id of such a line begins. The rest of it is the call's own. */
    private static final String PREFIX = "call:";
    private final ImageView icon;
    private final TextView title, detail;
    final TextView again;
    private final float density;

    CallCard(Context context) {
        super(context);
        density = getResources().getDisplayMetrics().density;
        setOrientation(VERTICAL);
        setPadding(dp(12), dp(12), dp(12), dp(12));
        LinearLayout top = new LinearLayout(context);
        top.setGravity(Gravity.CENTER_VERTICAL);
        icon = new ImageView(context);
        icon.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        LayoutParams round = new LayoutParams(dp(40), dp(40));
        round.setMarginEnd(dp(12));
        top.addView(icon, round);
        LinearLayout words = new LinearLayout(context);
        words.setOrientation(VERTICAL);
        title = new TextView(context);
        title.setTextSize(16);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        words.addView(title);
        detail = new TextView(context);
        detail.setTextSize(13);
        words.addView(detail);
        top.addView(words, new LayoutParams(0, -2, 1));
        addView(top, new LayoutParams(-1, -2));
        again = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        again.setTextSize(15);
        again.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        again.setGravity(Gravity.CENTER);
        // A target of 48 dp, of which the pill fills 40.
        LayoutParams key = new LayoutParams(-1, dp(48));
        key.topMargin = dp(8);
        addView(again, key);
    }

    static boolean shows(NativeInbox.Message message) { return message.event() && message.id.startsWith(PREFIX); }

    static boolean video(NativeInbox.Message message) { return message.body.toLowerCase(java.util.Locale.ROOT).contains("video"); }

    /** {@code time} stands where a missed call has no length. */
    void bind(NativeInbox.Message message, boolean mine, String time, Palette palette) {
        int dot = message.body.indexOf(" · ");
        boolean missed = message.body.startsWith("Missed");
        setBackground(shape(palette.incoming, 18));
        title.setText(dot < 0 ? message.body : message.body.substring(0, dot));
        title.setTextColor(palette.ink);
        detail.setText(dot < 0 ? time : message.body.substring(dot + 3));
        detail.setTextColor(palette.secondary);
        int faint = palette.ink & 0xffffff | 0x1f000000;
        icon.setBackground(shape(missed ? palette.danger : faint, 20));
        icon.setImageDrawable(ChatHeaderIcon.drawable(
                missed ? ChatHeaderIcon.Icon.CALL_MISSED : video(message) ? ChatHeaderIcon.Icon.VIDEO : ChatHeaderIcon.Icon.PHONE,
                missed ? palette.inkOn(palette.danger) : palette.ink));
        again.setText(mine ? "Call again" : "Call back");
        again.setTextColor(palette.ink);
        again.setBackground(new android.graphics.drawable.InsetDrawable(shape(faint, 12), 0, dp(4), 0, dp(4)));
    }

    private GradientDrawable shape(int color, int corner) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(color);
        shape.setCornerRadius(corner * density);
        return shape;
    }

    private int dp(int value) { return Math.round(value * density); }
}
