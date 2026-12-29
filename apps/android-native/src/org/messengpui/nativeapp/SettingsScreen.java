package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.LayerDrawable;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.function.Consumer;

/**
 * Settings, full screen, over the screen that opened it, which stays as it is underneath.
 * {@link SettingsRows} decides what is there and {@link SettingsList} draws it. Names are never
 * logged or saved here.
 */
final class SettingsScreen implements SettingsList.Host {
    /** What the signed-in screen knows and does. All on the main thread. */
    interface Host {
        SettingsRows.Facts facts();
        /** The signed-in account, or null. */
        String account();
        /** The account's saved name, "" when none is saved. */
        void name(Consumer<String> done);
        /** Paints the account's saved picture over the initial. Never asks the server for it. */
        void avatar(TextView picture);
        void press(SettingsRows.Id id);
        void set(SettingsRows.Id id, boolean on);
        void dark(DarkMode.Choice choice);
        /** How long away before app lock asks again. */
        void lockAfter(long delay);
    }

    private final Activity activity;
    private final Palette palette;
    private final Host host;
    private final Runnable closed;
    private Dialog dialog;
    private AlertDialog chooser;
    private SettingsList list;
    /** The account {@link #name} was read for. */
    private String account;
    private String name = "";
    private boolean done;

    SettingsScreen(Activity activity, Palette palette, Host host, Runnable closed) {
        this.activity = activity;
        this.palette = palette;
        this.host = host;
        this.closed = closed;
    }

    void show() {
        dialog = FullScreen.dialog(activity, palette);
        TextView back = ScreenParts.backButton(activity, this::dismiss);
        back.setTextColor(palette.link);
        TextView title = ScreenParts.text(activity, "Settings", 22, palette.ink);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        ScreenParts.heading(title);
        // The views take the activity's theme, which colors the switches as the rest of the app.
        LinearLayout content = FullScreen.column(activity, dialog, palette, back, title);
        ChatHeaderIcon.apply(back, ChatHeaderIcon.Icon.BACK, ScreenParts.dp(activity, 48));
        list = new SettingsList(content, palette, this);
        dialog.setOnDismissListener(d -> finished());
        refresh();
        FullScreen.show(dialog);
    }

    /** Shows the present values. */
    void refresh() {
        if (done) return;
        // App lock may just have been turned on or off from here.
        LockGate.guard(dialog.getWindow());
        String now = host.account();
        if (now != null && !now.equals(account)) {
            account = now;
            name = "";
            host.name(read -> {
                if (done || !now.equals(account) || read.equals(name)) return;
                name = read;
                refresh();
            });
        }
        SettingsRows.Facts facts = host.facts();
        list.show(account, facts.loggedOut || now == null ? "" : name, SettingsRows.of(facts));
    }

    void dismiss() {
        if (dialog != null) dialog.dismiss();
        finished();
    }

    private void finished() {
        if (done) return;
        done = true;
        if (chooser != null) chooser.dismiss();
        closed.run();
    }

    @Override public void avatar(TextView picture) { host.avatar(picture); }

    @Override public void press(SettingsRows.Id id) {
        if (done) return;
        if (id == SettingsRows.Id.DARK_MODE) chooseDarkMode();
        else if (id == SettingsRows.Id.APP_ICON) chooseAppIcon();
        else if (id == SettingsRows.Id.LOCK_AFTER) chooseLockDelay();
        else host.press(id);
    }

    @Override public void set(SettingsRows.Id id, boolean on) {
        if (done) return;
        host.set(id, on);
        // One switch can change what another row may do.
        content().post(this::refresh);
    }

    private android.view.View content() { return dialog.getWindow().getDecorView(); }

    private void chooseDarkMode() {
        DarkMode.Choice[] choices = DarkMode.Choice.values();
        String[] labels = new String[choices.length];
        for (int i = 0; i < choices.length; i++) labels[i] = choices[i].label;
        chooser = new AlertDialog.Builder(activity).setTitle("Dark mode")
                .setSingleChoiceItems(labels, host.facts().dark.ordinal(), (d, index) -> {
                    d.dismiss();
                    if (done) return;
                    host.dark(choices[index]);
                    refresh();
                }).setNegativeButton("Cancel", null).create();
        chooser.show();
    }

    private void chooseAppIcon() {
        chooser = new AlertDialog.Builder(activity).setTitle("App icon")
                .setSingleChoiceItems(AppIcon.LABELS, AppIcon.chosen(activity), (d, index) -> {
                    d.dismiss();
                    if (done) return;
                    AppIcon.choose(activity, index);
                    refresh();
                }).setNegativeButton("Cancel", null).create();
        chooser.show();
    }

    private void chooseLockDelay() {
        String now = host.facts().lockAfter;
        chooser = new AlertDialog.Builder(activity).setTitle("Lock after")
                .setSingleChoiceItems(AppLock.LABELS, java.util.Arrays.asList(AppLock.LABELS).indexOf(now),
                        (d, index) -> {
                            d.dismiss();
                            if (done) return;
                            host.lockAfter(AppLock.DELAYS[index]);
                            refresh();
                        }).setNegativeButton("Cancel", null).create();
        chooser.show();
    }

    @Override public Drawable icon(SettingsRows.Row row) { return icon(palette, row); }

    /** A row's mark on its round ground, here and on the Menu page. */
    static Drawable icon(Palette palette, SettingsRows.Row row) {
        GradientDrawable circle = new GradientDrawable();
        circle.setShape(GradientDrawable.OVAL);
        circle.setColor(palette.surface);
        int color = !row.enabled ? palette.subtle : row.danger ? palette.danger : palette.ink;
        return new LayerDrawable(new Drawable[] {circle, ChatHeaderIcon.drawable(mark(row.id), color)});
    }

    private static ChatHeaderIcon.Icon mark(SettingsRows.Id id) {
        switch (id) {
            case REQUESTS: return ChatHeaderIcon.Icon.REQUESTS;
            case SPAM: return ChatHeaderIcon.Icon.SPAM;
            case ARCHIVED: return ChatHeaderIcon.Icon.ARCHIVE;
            case DARK_MODE: return ChatHeaderIcon.Icon.MOON;
            case APP_ICON: return ChatHeaderIcon.Icon.PHOTOS;
            case SOUNDS: return ChatHeaderIcon.Icon.BELL;
            case BACKGROUND: return ChatHeaderIcon.Icon.SIGNAL;
            case LINKS: return ChatHeaderIcon.Icon.CHATS;
            case PREVIEWS: return ChatHeaderIcon.Icon.PREVIEW;
            case BUBBLES: return ChatHeaderIcon.Icon.BUBBLE;
            case DATA_SAVER: return ChatHeaderIcon.Icon.DATA;
            case OWN_ACTIVE: return ChatHeaderIcon.Icon.PERSON;
            case SEE_ACTIVE: return ChatHeaderIcon.Icon.PERSON;
            case STORIES: return ChatHeaderIcon.Icon.CHATS;
            case EMOTICONS: return ChatHeaderIcon.Icon.FACE;
            case SAVE_PHOTOS: return ChatHeaderIcon.Icon.PHOTOS;
            case APP_LOCK: case LOCK_AFTER: return ChatHeaderIcon.Icon.LOCK;
            case RESTORE: return ChatHeaderIcon.Icon.ARCHIVE;
            case ACTIVITY: return ChatHeaderIcon.Icon.SEEN;
            case SENDING: return ChatHeaderIcon.Icon.SEND;
            case CONNECTION: return ChatHeaderIcon.Icon.SIGNAL;
            case BLOCKED: case RESTRICTED: return ChatHeaderIcon.Icon.BLOCK;
            case DELIVERY: return ChatHeaderIcon.Icon.REQUESTS;
            case OWN_LINK: return ChatHeaderIcon.Icon.CODE;
            case SETTINGS: case VERSION: return ChatHeaderIcon.Icon.SETTINGS;
            case LOG_OUT: default: return ChatHeaderIcon.Icon.LOG_OUT;
        }
    }
}
