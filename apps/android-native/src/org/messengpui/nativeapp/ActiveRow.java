package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.util.ArrayList;
import java.util.List;
import java.util.function.BiConsumer;
import java.util.function.Consumer;

/**
 * The people who are active now, above the chats: only those of the chats listed, and only while
 * there is somebody. Implementation choice.
 */
final class ActiveRow {
    static final int MOST = 20;

    final HorizontalScrollView view;
    private final LinearLayout people;
    private final Context context;
    private final Palette palette;
    private final float density;
    private final Consumer<String> open;
    private final BiConsumer<TextView, String> picture;
    /** Each shown chat and name, to build the row again only when they change. */
    private List<String> shown = new ArrayList<>();

    ActiveRow(Context context, Palette palette, float density, Consumer<String> open,
            BiConsumer<TextView, String> picture) {
        this.context = context;
        this.palette = palette;
        this.density = density;
        this.open = open;
        this.picture = picture;
        view = new HorizontalScrollView(context);
        view.setHorizontalScrollBarEnabled(false);
        people = new LinearLayout(context);
        people.setPadding(dp(10), dp(4), dp(10), dp(4));
        view.addView(people);
        view.setVisibility(View.GONE);
    }

    private int dp(int n) { return Math.round(density * n); }

    /** @param chats the one-to-one chats of active people, in the list's order */
    void show(List<NativeInbox.Message> chats) {
        int count = Math.min(chats.size(), MOST);
        List<String> now = new ArrayList<>(count * 2);
        for (int i = 0; i < count; i++) {
            now.add(chats.get(i).threadId);
            now.add(NativeWebInbox.title(chats.get(i)));
        }
        view.setVisibility(count == 0 ? View.GONE : View.VISIBLE);
        if (now.equals(shown)) return;
        shown = now;
        people.removeAllViews();
        for (int i = 0; i < count; i++) people.addView(person(now.get(i * 2), now.get(i * 2 + 1)),
                new LinearLayout.LayoutParams(dp(76), -2));
    }

    private View person(String thread, String name) {
        LinearLayout column = new LinearLayout(context);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setGravity(Gravity.CENTER_HORIZONTAL);
        column.setPadding(dp(4), dp(4), dp(4), dp(4));
        column.setFocusable(true);
        TextView avatar = new TextView(context);
        GradientDrawable circle = new GradientDrawable();
        circle.setCornerRadius(dp(28));
        circle.setColor(NativeInboxAdapter.avatarColor(thread));
        avatar.setBackground(circle);
        avatar.setGravity(Gravity.CENTER);
        avatar.setTextSize(22);
        avatar.setTextColor(Color.WHITE);
        avatar.setText(NativeInboxAdapter.initial(name));
        avatar.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        avatar.setForeground(new PresenceDot(palette.background, density,
                column.getLayoutDirection() == View.LAYOUT_DIRECTION_RTL));
        picture.accept(avatar, thread);
        column.addView(avatar, new LinearLayout.LayoutParams(dp(56), dp(56)));
        TextView label = new TextView(context);
        label.setText(name);
        label.setTextSize(12);
        label.setTextColor(palette.ink);
        label.setGravity(Gravity.CENTER_HORIZONTAL);
        label.setSingleLine(true);
        label.setEllipsize(TextUtils.TruncateAt.END);
        column.addView(label, new LinearLayout.LayoutParams(-1, -2));
        column.setContentDescription(name + Presence.SPOKEN);
        column.setOnClickListener(tapped -> open.accept(thread));
        return column;
    }
}
