package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.graphics.Color;
import android.graphics.Outline;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.LayerDrawable;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewOutlineProvider;
import android.view.Window;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.io.File;
import java.util.Locale;
import java.util.function.Consumer;

/**
 * One chat's details, full screen: picture, name, what protects the chat, round buttons, then grouped
 * rows. {@link ChatDetails} decides what is there; this draws it and reads the saved chat again after
 * each change. Names are never logged or saved here.
 */
final class ChatDetailsScreen {
    /** What the screen borrows from the chat. Callbacks are delivered on the main thread. */
    interface Host {
        /** The saved chat, or null when it cannot be read. */
        void chat(Consumer<ChatManageFlow.Chat> done);
        /** The heading the chat shows, which may be empty. */
        void name(Consumer<String> done);
        ChatDetails details(ChatManageFlow.Chat chat);
        void avatar(TextView view);
        /** Behind the initial of a chat without a picture, the same as in the chat list. */
        int pictureColor();
        /** The chat's color. */
        int accent();
        /** Whether this chat has been deleted here. */
        boolean gone();
        void run(ChatDetails.Item item, ChatManageFlow.Chat chat);
    }

    private static final long CHECK_MS = 200;

    private final Activity activity;
    private final String path, account;
    private final Palette palette;
    private final Host host;
    private final Runnable closed;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable changed = () -> main.post(this::later);
    private final Runnable check = this::refresh;
    private NativeInbox.Changes changes;
    private Dialog dialog;
    private Context context;
    private LinearLayout content;
    private TextView back, picture;
    private ChatManageFlow.Chat chat;
    private String name = "", drawn;
    /** Whether the chat has been read once, so that losing it means it was removed. */
    private boolean known;
    /** Whether the last read found nothing. One failed read also looks like that, so a second one decides. */
    private boolean missing;
    private boolean done;

    ChatDetailsScreen(Activity activity, String account, Palette palette, Host host, Runnable closed) {
        this.activity = activity;
        this.account = account;
        this.palette = palette;
        this.host = host;
        this.closed = closed;
        this.path = new File(activity.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getPath();
    }

    private int dp(int n) { return Math.round(activity.getResources().getDisplayMetrics().density * n); }

    private TextView text(CharSequence value, int size, int color) {
        TextView view = new TextView(context);
        view.setText(value);
        view.setTextSize(size);
        view.setTextColor(color);
        return view;
    }

    private static void heading(TextView view) {
        if (Build.VERSION.SDK_INT >= 28) view.setAccessibilityHeading(true);
    }

    /** A column that TalkBack reads and presses as one button. */
    private LinearLayout tap(Runnable run) {
        LinearLayout view = new LinearLayout(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        view.setOrientation(LinearLayout.VERTICAL);
        view.setFocusable(true);
        view.setOnClickListener(v -> { if (!done && !MessengerSyncState.signingOut) run.run(); });
        TypedValue touch = new TypedValue();
        if (context.getTheme().resolveAttribute(android.R.attr.selectableItemBackground, touch, true))
            view.setBackgroundResource(touch.resourceId);
        return view;
    }

    /** Shows the screen with what was already read, then keeps it current. */
    void show(ChatManageFlow.Chat first, String title) {
        dialog = new Dialog(activity, palette.dark ? android.R.style.Theme_Material_NoActionBar
                : android.R.style.Theme_Material_Light_NoActionBar);
        context = dialog.getContext();
        chat = first;
        known = first != null;
        name = title == null ? "" : title;

        LinearLayout column = new LinearLayout(context);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setBackgroundColor(palette.background);
        column.setFitsSystemWindows(true);

        LinearLayout header = new LinearLayout(context);
        header.setGravity(Gravity.CENTER_VERTICAL);
        header.setPadding(dp(4), dp(4), dp(4), 0);
        back = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        back.setContentDescription("Back");
        back.setFocusable(true);
        back.setOnClickListener(v -> dismiss());
        header.addView(back, new LinearLayout.LayoutParams(dp(48), dp(48)));
        column.addView(header);

        ScrollView scroll = new ScrollView(context);
        content = new LinearLayout(context);
        content.setOrientation(LinearLayout.VERTICAL);
        content.setPadding(0, 0, 0, dp(24));
        scroll.addView(content, new ScrollView.LayoutParams(-1, -2));
        column.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));

        dialog.setContentView(column);
        dialog.setOnDismissListener(d -> finished());
        Window window = dialog.getWindow();
        if (window != null) FullScreen.apply(window, palette);
        render();
        dialog.show();
        if (window != null) window.setLayout(-1, -1);
        changes = NativeInbox.Changes.observe(path, account, changed);
    }

    void dismiss() {
        if (dialog != null) dialog.dismiss();
        finished();
    }

    private void finished() {
        if (done) return;
        done = true;
        if (changes != null) changes.remove(changed);
        main.removeCallbacks(check);
        closed.run();
    }

    private void later() {
        if (done) return;
        main.removeCallbacks(check);
        main.postDelayed(check, CHECK_MS);
    }

    /** Reads the chat again and redraws what changed. A removed chat closes the screen. */
    void refresh() {
        if (done) return;
        if (host.gone()) {
            dismiss();
            return;
        }
        host.chat(read -> {
            if (done) return;
            if (read == null && known) {
                if (missing) {
                    dismiss();
                    return;
                }
                missing = true;
                later();
                return;
            }
            missing = false;
            chat = read;
            known |= read != null;
            render();
            // Asks for a newer picture, such as a group photo just changed; the rows need not be redrawn for it.
            if (picture != null) host.avatar(picture);
            host.name(title -> {
                if (done || title == null || title.equals(name)) return;
                name = title;
                render();
            });
        });
    }

    private void render() {
        ChatDetails details = host.details(chat);
        String title = !name.trim().isEmpty() ? name.trim()
                : chat != null && !chat.shownName().isEmpty() ? chat.shownName() : "Chat";
        int accent = palette.legible(host.accent());
        StringBuilder shown = new StringBuilder(title).append('\n').append(details.line).append('\n')
                .append(details.muted).append('\n').append(accent);
        for (ChatDetails.Item item : details.buttons) shown.append('\n').append(item.label);
        for (ChatDetails.Section section : details.sections)
            for (ChatDetails.Item item : section.rows)
                shown.append('\n').append(item.label).append('\t').append(item.note);
        // Rebuilding would move TalkBack's focus, so an unchanged screen is left alone.
        if (shown.toString().equals(drawn)) return;
        drawn = shown.toString();

        back.setTextColor(accent);
        ChatHeaderIcon.apply(back, ChatHeaderIcon.Icon.BACK, dp(48));
        content.removeAllViews();

        picture = text(title.substring(0, title.offsetByCodePoints(0, 1)).toUpperCase(Locale.getDefault()), 38, Color.WHITE);
        picture.setGravity(Gravity.CENTER);
        picture.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        GradientDrawable oval = new GradientDrawable();
        oval.setShape(GradientDrawable.OVAL);
        oval.setColor(host.pictureColor());
        picture.setBackground(oval);
        picture.setOutlineProvider(new ViewOutlineProvider() {
            @Override public void getOutline(View view, Outline outline) {
                outline.setOval(0, 0, view.getWidth(), view.getHeight());
            }
        });
        picture.setClipToOutline(true);
        LinearLayout.LayoutParams round = new LinearLayout.LayoutParams(dp(96), dp(96));
        round.gravity = Gravity.CENTER_HORIZONTAL;
        content.addView(picture, round);
        host.avatar(picture);

        TextView heading = text(title, 22, palette.ink);
        heading.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        heading(heading);
        centered(heading, 12);
        if (!details.line.isEmpty()) centered(text(details.line, 14, palette.muted), 4);
        if (!details.muted.isEmpty()) centered(text(details.muted, 14, palette.muted), 4);

        LinearLayout buttons = new LinearLayout(context);
        buttons.setBaselineAligned(false);
        buttons.setPadding(dp(8), dp(16), dp(8), dp(4));
        for (ChatDetails.Item item : details.buttons)
            buttons.addView(button(item, details, accent), new LinearLayout.LayoutParams(0, -2, 1));
        content.addView(buttons, new LinearLayout.LayoutParams(-1, -2));

        for (ChatDetails.Section section : details.sections) {
            TextView title2 = text(section.heading, 14, palette.muted);
            title2.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
            title2.setPadding(dp(16), dp(20), dp(16), dp(4));
            heading(title2);
            content.addView(title2, new LinearLayout.LayoutParams(-1, -2));
            for (ChatDetails.Item item : section.rows) content.addView(row(item), new LinearLayout.LayoutParams(-1, -2));
        }
    }

    private void centered(TextView view, int top) {
        view.setGravity(Gravity.CENTER);
        view.setPadding(dp(24), dp(top), dp(24), 0);
        content.addView(view, new LinearLayout.LayoutParams(-1, -2));
    }

    private View button(ChatDetails.Item item, ChatDetails details, int accent) {
        LinearLayout button = tap(() -> host.run(item, chat));
        button.setGravity(Gravity.CENTER_HORIZONTAL);
        button.setPadding(dp(4), dp(4), dp(4), dp(8));
        View icon = new View(context);
        icon.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        icon.setDuplicateParentStateEnabled(true);
        GradientDrawable circle = new GradientDrawable();
        circle.setShape(GradientDrawable.OVAL);
        circle.setColor(palette.surface);
        Drawable mark = ChatHeaderIcon.drawable(icon(item), accent);
        icon.setBackground(new LayerDrawable(new Drawable[] {circle, mark}));
        button.addView(icon, new LinearLayout.LayoutParams(dp(48), dp(48)));
        TextView label = text(item.label, 13, palette.ink);
        label.setGravity(Gravity.CENTER);
        label.setPadding(0, dp(4), 0, 0);
        button.addView(label, new LinearLayout.LayoutParams(-1, -2));
        button.setContentDescription(item.id == ChatDetails.Id.MUTE && !details.muted.isEmpty()
                ? item.label + ". " + details.muted
                : item.id == ChatDetails.Id.SEARCH ? ChatDetails.SEARCH_SPOKEN : item.label);
        return button;
    }

    private static ChatHeaderIcon.Icon icon(ChatDetails.Item item) {
        switch (item.id) {
            case AUDIO_CALL: return ChatHeaderIcon.Icon.PHONE;
            case VIDEO_CALL: return ChatHeaderIcon.Icon.VIDEO;
            case SEARCH: return ChatHeaderIcon.Icon.FIND;
            default: return "Unmute".equals(item.label) ? ChatHeaderIcon.Icon.BELL_OFF : ChatHeaderIcon.Icon.BELL;
        }
    }

    private View row(ChatDetails.Item item) {
        LinearLayout row = tap(() -> host.run(item, chat));
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setMinimumHeight(dp(52));
        row.setPadding(dp(16), dp(10), dp(16), dp(10));
        row.addView(text(item.label, 16, item.danger ? palette.danger : palette.ink),
                new ViewGroup.LayoutParams(-1, -2));
        if (!item.note.isEmpty()) row.addView(text(item.note, 13, palette.muted), new ViewGroup.LayoutParams(-1, -2));
        return row;
    }
}
