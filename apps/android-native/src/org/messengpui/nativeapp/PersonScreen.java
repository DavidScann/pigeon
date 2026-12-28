package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.graphics.Typeface;
import android.view.Gravity;
import android.view.ViewGroup;
import android.widget.LinearLayout;
import android.widget.TextView;

/**
 * One person's page, full screen. {@link PersonPage} decides what is there. Only the picture may be
 * fetched: the name and the groups are what is saved here, and Facebook opens only on a tap of "View profile".
 */
final class PersonScreen {
    /** What the page borrows from the chat. Called on the main thread. */
    interface Host {
        /** Paints their picture, if there is one. */
        void picture(TextView view, String id);
        /** Opens the search for a person there is no chat with yet. */
        void find(String id, String name);
        /** Opens a chat, closing what is above it. */
        void openChat(String thread);
        void call(String thread, boolean video);
        void newGroup(String id, String name);
    }

    private final Activity activity;
    private final Palette palette;
    private final Host host;
    private Dialog dialog;

    PersonScreen(Activity activity, Palette palette, Host host) {
        this.activity = activity;
        this.palette = palette;
        this.host = host;
    }

    private int dp(int n) { return ScreenParts.dp(activity, n); }

    /** {@code chat} is the saved one-to-one chat, or null. {@code saved} is what the group calls them. */
    void show(String id, PersonPage person, String chat, String saved) {
        dismiss();
        dialog = FullScreen.dialog(activity, palette);
        Context context = dialog.getContext();
        TextView back = ScreenParts.backButton(context, this::dismiss);
        back.setTextColor(palette.link);
        LinearLayout content = FullScreen.column(context, dialog, palette, back, null);
        ChatHeaderIcon.apply(back, ChatHeaderIcon.Icon.BACK, dp(48));
        String name = person.name.isEmpty() ? saved : person.name;
        String title = name.isEmpty() ? PersonPage.UNNAMED : name;
        TextView picture = ScreenParts.picture(content, NativeInboxAdapter.initial(title),
                NativeInboxAdapter.avatarColor(id));
        host.picture(picture, id);
        TextView heading = ScreenParts.text(context, title, 22, palette.ink);
        heading.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        ScreenParts.heading(heading);
        ScreenParts.centered(content, heading, 16);

        for (String action : person.actions(id, chat != null)) {
            Runnable run;
            if (PersonPage.MESSAGE.equals(action)) run = () -> {
                dismiss();
                if (chat != null) host.openChat(chat); else host.find(id, person.name);
            };
            else if (PersonPage.AUDIO.equals(action)) run = () -> host.call(chat, false);
            else if (PersonPage.VIDEO.equals(action)) run = () -> host.call(chat, true);
            else if (PersonPage.PROFILE.equals(action)) run = () -> ChatLinks.openProfile(activity, id);
            else run = () -> { dismiss(); host.newGroup(id, person.name); };
            row(context, content, action,
                    PersonPage.PROFILE.equals(action) ? PersonPage.PROFILE_NOTE : "", run);
        }
        if (!person.groups.isEmpty()) {
            content.addView(ScreenParts.sectionHeading(context, PersonPage.GROUPS, palette.muted),
                    new LinearLayout.LayoutParams(-1, -2));
            for (PersonPage.Group group : person.groups)
                row(context, content, group.title, "", () -> { dismiss(); host.openChat(group.thread); });
        }
        FullScreen.show(dialog);
    }

    private void row(Context context, LinearLayout content, String label, String note, Runnable run) {
        LinearLayout row = new LinearLayout(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        row.setOrientation(LinearLayout.VERTICAL);
        row.setFocusable(true);
        row.setOnClickListener(view -> { if (!MessengerSyncState.signingOut) run.run(); });
        ScreenParts.touchable(row);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setMinimumHeight(dp(note.isEmpty() ? 56 : 72));
        row.setPadding(dp(16), dp(8), dp(16), dp(8));
        row.addView(ScreenParts.text(context, label, 16, palette.ink), new ViewGroup.LayoutParams(-1, -2));
        if (!note.isEmpty())
            row.addView(ScreenParts.text(context, note, 14, palette.muted), new ViewGroup.LayoutParams(-1, -2));
        content.addView(row, new LinearLayout.LayoutParams(-1, -2));
    }

    void dismiss() {
        if (dialog != null) dialog.dismiss();
        dialog = null;
    }
}
