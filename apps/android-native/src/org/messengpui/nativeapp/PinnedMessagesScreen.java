package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.graphics.Typeface;
import android.os.Handler;
import android.os.Looper;
import android.text.format.DateUtils;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.io.File;
import java.util.concurrent.RejectedExecutionException;

/**
 * One chat's pinned messages, latest pinned first, as saved on this device; nothing is fetched. A tap shows
 * the message in the chat.
 *
 * <p>Implementation choice: the arrangement is not taken from a capture of Messenger. The title is the
 * reference app's.
 */
final class PinnedMessagesScreen {
    static final String TITLE = "Pinned messages", FAILED = "Couldn’t load pinned messages. Tap to try again.";

    interface Host {
        /** Whether the chat was deleted. */
        boolean gone();
        void showInChat(NativeInbox.Message row);
        void unpin(String id);
    }

    private static final long REREAD_MS = 200;

    private final Activity activity;
    private final String account, path, thread;
    private final Palette palette;
    private final Host host;
    private final Runnable closed;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable changed = () -> main.post(this::later);
    private final Runnable reread = this::load;
    private NativeInbox.Changes changes;
    private Dialog dialog;
    private LinearLayout content;
    /** What is drawn, so an unrelated change does not move a screen reader or the scroll position. */
    private String drawn;
    private int generation;
    private boolean done;

    PinnedMessagesScreen(Activity activity, String account, String thread, Palette palette, Host host,
            Runnable closed) {
        this.activity = activity;
        this.account = account;
        this.thread = thread;
        this.palette = palette;
        this.host = host;
        this.closed = closed;
        this.path = new File(activity.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getPath();
    }

    void show() {
        dialog = FullScreen.dialog(activity, palette);
        TextView back = ScreenParts.backButton(activity, this::dismiss);
        back.setTextColor(palette.link);
        TextView title = ScreenParts.text(activity, TITLE, 21, palette.ink);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        ScreenParts.heading(title);
        content = FullScreen.column(activity, dialog, palette, back, title);
        ChatHeaderIcon.apply(back, ChatHeaderIcon.Icon.BACK, ScreenParts.dp(activity, 48));
        ScreenParts.centered(content, ScreenParts.text(activity, "Loading…", 15, palette.muted), 32);
        dialog.setOnDismissListener(d -> finished());
        FullScreen.show(dialog);
        changes = NativeInbox.Changes.observe(path, account, changed);
        load();
    }

    void dismiss() {
        if (dialog != null) dialog.dismiss();
        finished();
    }

    private void finished() {
        if (done) return;
        done = true;
        if (changes != null) changes.remove(changed);
        main.removeCallbacks(reread);
        closed.run();
    }

    private void later() {
        if (done) return;
        main.removeCallbacks(reread);
        main.postDelayed(reread, REREAD_MS);
    }

    private void load() {
        if (done) return;
        if (host.gone()) {
            dismiss();
            return;
        }
        int asked = ++generation;
        try {
            NativeInbox.execute(() -> {
                NativeInbox.Message[] pins = NativeInbox.locked(
                        () -> NativeInbox.pinsNative(path, account, thread), null, null);
                main.post(() -> {
                    if (!done && asked == generation) draw(pins);
                });
            });
        } catch (RejectedExecutionException busy) {
            draw(null);
        }
    }

    private void draw(NativeInbox.Message[] pins) {
        if (pins == null) {
            // A list already on screen stays.
            if (drawn != null) return;
            content.removeAllViews();
            TextView failed = ScreenParts.text(activity, FAILED, 15, palette.muted);
            failed.setFocusable(true);
            failed.setOnClickListener(v -> load());
            ScreenParts.centered(content, failed, 32);
            return;
        }
        StringBuilder now = new StringBuilder();
        for (NativeInbox.Message pin : pins) {
            now.append(pin.id).append('\n').append(pin.senderId).append('\n').append(pin.senderName).append('\n')
                    .append(pin.body).append('\n');
        }
        if (now.toString().equals(drawn)) return;
        drawn = now.toString();
        content.removeAllViews();
        PinnedList.fill(content, palette, account, pins, this::when, host::showInChat, host::unpin);
    }

    /** When the message was sent; the time it was pinned is not shown. */
    private String when(long at) {
        return at <= 0 ? "" : DateUtils.formatDateTime(activity, at,
                DateUtils.FORMAT_SHOW_DATE | DateUtils.FORMAT_SHOW_TIME | DateUtils.FORMAT_ABBREV_MONTH);
    }
}
