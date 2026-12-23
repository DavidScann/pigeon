package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.util.List;

/** The recent searches, in place of the chat list while its empty search box is in use. */
final class RecentPanel extends ScrollView {
    static final String HEADING = "Recent", CLEAR = "Clear all";

    interface Host {
        void open(String thread);
        void remove(String thread);
        void clear();
        /** Fills the row's picture and hands the name over, at once or later. */
        void describe(String thread, TextView picture, java.util.function.Consumer<String> name);
    }

    private final float density;
    private final Palette palette;
    private final Host host;
    private final LinearLayout column;
    private List<String> shown;

    RecentPanel(Context context, float density, Palette palette, Host host) {
        super(context);
        this.density = density;
        this.palette = palette;
        this.host = host;
        column = new LinearLayout(context);
        column.setOrientation(LinearLayout.VERTICAL);
        addView(column, new LayoutParams(-1, -2));
        setVisibility(View.GONE);
    }

    private int dp(float value) { return Math.round(value * density); }

    private TextView text(String words, int size, int color) {
        TextView view = new TextView(getContext());
        view.setText(words);
        view.setTextSize(size);
        view.setTextColor(color);
        return ScreenParts.fromStart(view);
    }

    private TextView button(String words, String spoken, Runnable run) {
        TextView view = new TextView(getContext()) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        view.setText(words);
        view.setTextSize(16);
        view.setTextColor(palette.link);
        view.setGravity(Gravity.CENTER);
        view.setMinHeight(dp(48));
        view.setPadding(dp(16), 0, dp(16), 0);
        view.setFocusable(true);
        view.setContentDescription(spoken);
        view.setOnClickListener(clicked -> run.run());
        return view;
    }

    /** Builds the rows, only when the list differs from the one on show. */
    void show(List<String> threads) {
        setVisibility(View.VISIBLE);
        if (threads.equals(shown)) return;
        shown = threads;
        column.removeAllViews();
        LinearLayout top = new LinearLayout(getContext());
        top.setGravity(Gravity.CENTER_VERTICAL);
        TextView heading = text(HEADING, 14, palette.muted);
        heading.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        heading.setPadding(dp(16), 0, 0, 0);
        top.addView(heading, new LinearLayout.LayoutParams(0, -2, 1));
        top.addView(button(CLEAR, "Clear all recent searches", host::clear), new LinearLayout.LayoutParams(-2, -2));
        column.addView(top, new LinearLayout.LayoutParams(-1, -2));
        for (String thread : threads) column.addView(row(thread), new LinearLayout.LayoutParams(-1, -2));
    }

    private View row(String thread) {
        LinearLayout row = new LinearLayout(getContext());
        row.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout open = new LinearLayout(getContext());
        open.setGravity(Gravity.CENTER_VERTICAL);
        open.setPadding(dp(16), dp(6), dp(4), dp(6));
        open.setFocusable(true);
        TextView picture = text("", 15, palette.ink);
        picture.setGravity(Gravity.CENTER);
        picture.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        GradientDrawable circle = new GradientDrawable();
        circle.setColor(NativeInboxAdapter.avatarColor(thread));
        circle.setCornerRadius(dp(20));
        picture.setBackground(circle);
        open.addView(picture, new LinearLayout.LayoutParams(dp(40), dp(40)));
        TextView name = text("Chat", 17, palette.ink);
        name.setMaxLines(1);
        name.setEllipsize(TextUtils.TruncateAt.END);
        name.setPaddingRelative(dp(12), 0, 0, 0);
        open.addView(name, new LinearLayout.LayoutParams(0, -2, 1));
        open.setContentDescription("Chat");
        open.setOnClickListener(view -> host.open(thread));
        row.addView(open, new LinearLayout.LayoutParams(0, -2, 1));
        TextView remove = button("\u2715", "Remove from recent searches", () -> host.remove(thread));
        row.addView(remove, new LinearLayout.LayoutParams(dp(48), -2));
        host.describe(thread, picture, title -> {
            if (title == null || title.trim().isEmpty()) return;
            name.setText(title);
            picture.setText(NativeInboxAdapter.initial(title));
            open.setContentDescription(title);
            remove.setContentDescription("Remove " + title + " from recent searches");
        });
        return row;
    }

    /** Forgets what is on show, so that the next {@link #show} reads names and pictures again. */
    void hide() {
        setVisibility(View.GONE);
        if (shown == null) return;
        shown = null;
        column.removeAllViews();
    }
}
