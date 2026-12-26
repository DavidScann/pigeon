package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Typeface;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.function.Consumer;
import java.util.function.LongFunction;

/**
 * The rows of {@link PinnedMessagesScreen}. The empty text, "Unpin" and "Message unavailable" are the
 * Messenger's words.
 */
final class PinnedList {
    static final String EMPTY_TITLE = "No pinned messages",
            EMPTY = "Messages pinned from this chat will appear here.", UNAVAILABLE = "Message unavailable",
            LOADING = "Loading…";

    private PinnedList() {}

    /** One row for each pin, or the empty text. A pin whose message is not saved can only be unpinned; {@code coming} says it may
     * still arrive. */
    static void fill(LinearLayout content, Palette palette, String owner, NativeInbox.Message[] pins,
            boolean coming, LongFunction<String> time, Consumer<NativeInbox.Message> open, Consumer<String> unpin) {
        Context context = content.getContext();
        if (pins.length == 0) {
            TextView title = ScreenParts.text(context, EMPTY_TITLE, 16, palette.ink);
            title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
            ScreenParts.heading(title);
            ScreenParts.centered(content, title, 48);
            ScreenParts.centered(content, ScreenParts.text(context, EMPTY, 14, palette.muted), 8);
            return;
        }
        for (NativeInbox.Message pin : pins) {
            boolean saved = !pin.senderId.isEmpty();
            LinearLayout row = new LinearLayout(context);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setPadding(ScreenParts.dp(context, 16), ScreenParts.dp(context, 4), ScreenParts.dp(context, 8),
                    ScreenParts.dp(context, 4));
            LinearLayout words = new LinearLayout(context) {
                @Override public CharSequence getAccessibilityClassName() {
                    return saved ? "android.widget.Button" : super.getAccessibilityClassName();
                }
            };
            words.setOrientation(LinearLayout.VERTICAL);
            words.setGravity(Gravity.CENTER_VERTICAL);
            words.setMinimumHeight(ScreenParts.dp(context, 56));
            words.setFocusable(saved);
            String spoken;
            if (saved) {
                String who = pin.senderId.equals(owner) ? "You" : pin.sender();
                String said = pin.display();
                String when = time.apply(pin.timestampMs);
                TextView name = line(context, who, 16, palette.ink);
                name.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
                words.addView(name);
                TextView excerpt = line(context, said, 14, palette.ink);
                excerpt.setMaxLines(3);
                excerpt.setEllipsize(TextUtils.TruncateAt.END);
                words.addView(excerpt);
                words.addView(line(context, when, 12, palette.muted));
                words.setContentDescription(who + ". " + said + ". " + when + ". Show in chat");
                words.setOnClickListener(v -> open.accept(pin));
                ScreenParts.touchable(words);
                spoken = "Unpin message from " + who + ": " + said;
            } else {
                // Read as the plain text it is: a description on its holder would say it twice.
                words.addView(ScreenParts.text(context, coming ? LOADING : UNAVAILABLE, 14, palette.muted));
                spoken = coming ? "Unpin message still loading" : "Unpin unavailable message";
            }
            row.addView(words, new LinearLayout.LayoutParams(0, -2, 1));
            TextView button = new TextView(context) {
                @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
            };
            button.setText("Unpin");
            button.setTextSize(14);
            button.setTextColor(palette.linkStrong);
            button.setGravity(Gravity.CENTER);
            button.setMinWidth(ScreenParts.dp(context, 64));
            button.setMinimumHeight(ScreenParts.dp(context, 48));
            button.setContentDescription(spoken);
            button.setFocusable(true);
            button.setOnClickListener(v -> unpin.accept(pin.id));
            ScreenParts.touchable(button);
            row.addView(button, new LinearLayout.LayoutParams(-2, -2));
            content.addView(row, new LinearLayout.LayoutParams(-1, -2));
        }
    }

    /** Words the row's own description already says. */
    private static TextView line(Context context, String value, int size, int color) {
        TextView view = ScreenParts.text(context, value, size, color);
        view.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        return view;
    }
}
