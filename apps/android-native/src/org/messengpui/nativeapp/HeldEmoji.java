package org.messengpui.nativeapp;

import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.TextView;

/**
 * The quick reaction while it is held: it rises from its button, above the finger, and grows to each size it can
 * be sent in. It is drawn over the whole window, so that nothing around the button moves, and once at its largest,
 * so that every size of it is sharp. The button is not seen meanwhile.
 */
final class HeldEmoji {
    private static final float DIM = 0.3f;

    private TextView button, shown;
    private ViewGroup window;
    /** How large the button's own emoji is beside the largest one. */
    private float rest;
    private float aside;
    private boolean away;

    /** Shows it at this size, 1 to {@link HoldToSize#LARGEST}, as large as the message will be. */
    void grow(TextView from, int size) {
        if (shown == null && !lift(from)) return;
        float to = EmojiText.bigScale(size) / EmojiText.bigScale(HoldToSize.LARGEST);
        float up = -from.getHeight();
        if (!PageMotion.allowed()) {
            place(to, 0, up);
            return;
        }
        shown.animate().scaleX(to).scaleY(to).translationX(0).translationY(up)
                .setDuration(PageMotion.ROW_MS).setInterpolator(PageMotion.SETTLE);
    }

    /** Paler while the finger is where letting go sends nothing. */
    void leaving(boolean on) {
        if (shown == null || on == away) return;
        away = on;
        float to = on ? DIM : 1;
        if (!PageMotion.allowed()) shown.setAlpha(to);
        else shown.animate().alpha(to).setDuration(PageMotion.PRESS_MS);
    }

    /** Sent, it makes way for the message. Thrown away, it goes back into its button. */
    void end(boolean back) {
        TextView gone = shown, key = button;
        ViewGroup over = window;
        if (gone == null) return;
        shown = null;
        button = null;
        window = null;
        away = false;
        gone.animate().cancel();
        if (!PageMotion.allowed() || !over.isAttachedToWindow()) {
            over.getOverlay().remove(gone);
            key.setAlpha(1);
            return;
        }
        if (back) gone.animate().scaleX(rest).scaleY(rest).translationX(aside).translationY(0).alpha(1);
        else {
            key.setAlpha(1);
            gone.animate().alpha(0);
        }
        gone.animate().setDuration(back ? PageMotion.POP_MS : PageMotion.PRESS_MS).setInterpolator(PageMotion.LEAVE).withEndAction(() -> {
            over.getOverlay().remove(gone);
            key.setAlpha(1);
        });
    }

    private boolean lift(TextView from) {
        View root = from.getRootView();
        if (!(root instanceof ViewGroup) || from.getWidth() == 0) return false;
        window = (ViewGroup) root;
        button = from;
        TextView made = new TextView(from.getContext());
        made.setText(from.getText());
        made.setIncludeFontPadding(false);
        made.setGravity(Gravity.CENTER);
        float largest = 16 * EmojiText.bigScale(HoldToSize.LARGEST);
        made.setTextSize(largest);
        made.setTextColor(from.getCurrentTextColor());
        made.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        int free = View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED);
        made.measure(free, free);
        int width = made.getMeasuredWidth(), height = made.getMeasuredHeight();
        int[] at = new int[2], origin = new int[2];
        from.getLocationInWindow(at);
        window.getLocationInWindow(origin);
        float middle = at[0] - origin[0] + from.getWidth() / 2f, low = at[1] - origin[1] + from.getHeight() / 2f;
        rest = from.getTextSize() / made.getTextSize();
        // Over the button, but whole: near the edge it stands a little further in.
        int margin = Math.round(8 * from.getResources().getDisplayMetrics().density);
        int left = Math.round(Math.max(margin, Math.min(window.getWidth() - margin - width, middle - width / 2f)));
        aside = middle - (left + width / 2f);
        // It grows upwards from the middle of its lower edge.
        int bottom = Math.round(low + height * rest / 2);
        made.layout(left, bottom - height, left + width, bottom);
        made.setPivotX(width / 2f);
        made.setPivotY(height);
        shown = made;
        place(rest, aside, 0);
        window.getOverlay().add(made);
        from.setAlpha(0);
        return true;
    }

    private void place(float scale, float x, float y) {
        shown.setScaleX(scale);
        shown.setScaleY(scale);
        shown.setTranslationX(x);
        shown.setTranslationY(y);
    }
}
