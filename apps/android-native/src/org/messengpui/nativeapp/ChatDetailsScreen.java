package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.LayerDrawable;
import android.os.Handler;
import android.os.Looper;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.LinearLayout;
import android.widget.Switch;
import android.widget.TextView;
import java.io.File;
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

    private int dp(int n) { return ScreenParts.dp(activity, n); }

    private TextView text(CharSequence value, int size, int color) {
        return ScreenParts.text(context, value, size, color);
    }

    /** A column that TalkBack reads and presses as one button. */
    private LinearLayout tap(Runnable run) {
        LinearLayout view = new LinearLayout(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        view.setOrientation(LinearLayout.VERTICAL);
        view.setFocusable(true);
        view.setOnClickListener(v -> { if (!done && !MessengerSyncState.signingOut) run.run(); });
        ScreenParts.touchable(view);
        return view;
    }

    /** Shows the screen with what was already read, then keeps it current. */
    void show(ChatManageFlow.Chat first, String title) {
        dialog = FullScreen.dialog(activity, palette);
        context = dialog.getContext();
        chat = first;
        known = first != null;
        name = title == null ? "" : title;

        back = ScreenParts.backButton(context, this::dismiss);
        content = FullScreen.column(context, dialog, palette, back, null);
        dialog.setOnDismissListener(d -> finished());
        render();
        FullScreen.show(dialog);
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
                .append(details.muted).append('\n').append(accent).append(details.notices);
        for (ChatDetails.Item item : details.buttons) shown.append('\n').append(item.label);
        for (ChatDetails.Section section : details.sections)
            for (ChatDetails.Item item : section.rows)
                shown.append('\n').append(item.label).append('\t').append(item.note).append('\t')
                        .append(item.checked).append(item.enabled);
        // Rebuilding would move TalkBack's focus, so an unchanged screen is left alone.
        if (shown.toString().equals(drawn)) return;
        drawn = shown.toString();

        back.setTextColor(accent);
        ChatHeaderIcon.apply(back, ChatHeaderIcon.Icon.BACK, dp(48));
        content.removeAllViews();

        picture = ScreenParts.picture(content, NativeInboxAdapter.initial(title), host.pictureColor());
        host.avatar(picture);

        TextView heading = text(title, 22, palette.ink);
        heading.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        ScreenParts.heading(heading);
        ScreenParts.centered(content, heading, 16);
        if (!details.line.isEmpty()) ScreenParts.centered(content, text(details.line, 14, palette.muted), 4);
        if (!details.muted.isEmpty()) ScreenParts.centered(content, text(details.muted, 14, palette.muted), 4);
        for (String notice : details.notices) {
            TextView said = text(notice, 14, palette.muted);
            said.setPadding(dp(16), 0, dp(16), 0);
            ScreenParts.centered(content, said, 8);
        }

        LinearLayout buttons = new LinearLayout(context);
        buttons.setBaselineAligned(false);
        buttons.setPadding(dp(16), dp(16), dp(16), dp(0));
        for (ChatDetails.Item item : details.buttons)
            buttons.addView(button(item, details, accent), new LinearLayout.LayoutParams(0, -2, 1));
        content.addView(buttons, new LinearLayout.LayoutParams(-1, -2));

        for (ChatDetails.Section section : details.sections) {
            content.addView(ScreenParts.sectionHeading(context, section.heading, palette.muted),
                    new LinearLayout.LayoutParams(-1, -2));
            for (ChatDetails.Item item : section.rows) content.addView(row(item), new LinearLayout.LayoutParams(-1, -2));
        }
    }

    private View button(ChatDetails.Item item, ChatDetails details, int accent) {
        LinearLayout button = tap(() -> host.run(item, chat));
        button.setGravity(Gravity.CENTER_HORIZONTAL);
        button.setPadding(dp(4), dp(4), dp(4), dp(4));
        View icon = new View(context);
        icon.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        icon.setDuplicateParentStateEnabled(true);
        GradientDrawable circle = new GradientDrawable();
        circle.setShape(GradientDrawable.OVAL);
        circle.setColor(palette.surface);
        Drawable mark = ChatHeaderIcon.drawable(icon(item), accent);
        icon.setBackground(new LayerDrawable(new Drawable[] {circle, mark}));
        button.addView(icon, new LinearLayout.LayoutParams(dp(48), dp(48)));
        TextView label = text(item.label, 12, palette.ink);
        ScreenParts.inCenter(label);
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
        if (item.checked != null) return toggle(item);
        LinearLayout row = tap(() -> host.run(item, chat));
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setMinimumHeight(dp(item.note.isEmpty() ? 56 : 72));
        row.setPadding(dp(16), dp(8), dp(16), dp(8));
        row.addView(text(item.label, 16, item.danger ? palette.danger : palette.ink),
                new ViewGroup.LayoutParams(-1, -2));
        if (!item.note.isEmpty()) row.addView(text(item.note, 14, palette.muted), new ViewGroup.LayoutParams(-1, -2));
        return row;
    }

    /** A row with a switch, pressed and read as one. */
    private View toggle(ChatDetails.Item item) {
        boolean checked = item.checked;
        LinearLayout row = new LinearLayout(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Switch"; }
            @Override public void onInitializeAccessibilityNodeInfo(AccessibilityNodeInfo info) {
                super.onInitializeAccessibilityNodeInfo(info);
                info.setCheckable(true);
                info.setChecked(checked);
            }
        };
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setMinimumHeight(dp(item.note.isEmpty() ? 56 : 72));
        row.setPadding(dp(16), dp(8), dp(16), dp(8));
        LinearLayout words = new LinearLayout(context);
        words.setOrientation(LinearLayout.VERTICAL);
        words.addView(text(item.label, 16, palette.ink), new ViewGroup.LayoutParams(-1, -2));
        if (!item.note.isEmpty()) words.addView(text(item.note, 14, palette.muted), new ViewGroup.LayoutParams(-1, -2));
        row.addView(words, new LinearLayout.LayoutParams(0, -2, 1));
        Switch mark = new Switch(context);
        mark.setChecked(checked);
        mark.setEnabled(item.enabled);
        mark.setClickable(false);
        mark.setFocusable(false);
        mark.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        row.addView(mark, new LinearLayout.LayoutParams(-2, -2));
        row.setContentDescription(item.note.isEmpty() ? item.label : item.label + ". " + item.note);
        row.setEnabled(item.enabled);
        if (item.enabled) {
            row.setFocusable(true);
            row.setOnClickListener(v -> { if (!done && !MessengerSyncState.signingOut) host.run(item, chat); });
            ScreenParts.touchable(row);
        }
        return row;
    }
}
