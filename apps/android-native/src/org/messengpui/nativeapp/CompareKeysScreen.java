package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.graphics.Typeface;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.io.File;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.RejectedExecutionException;

/** The public keys of an encrypted chat, to compare by eye. It reads saved state once and sends nothing. */
final class CompareKeysScreen {
    private final Activity activity;
    private final String account;
    private final ChatManageFlow.Chat chat;
    private final Palette palette;
    private final Runnable closed;
    private Dialog dialog;
    private Context context;
    private LinearLayout content;
    private TextView waiting;
    private boolean done;

    CompareKeysScreen(Activity activity, String account, ChatManageFlow.Chat chat, Palette palette,
            Runnable closed) {
        this.activity = activity;
        this.account = account;
        this.chat = chat;
        this.palette = palette;
        this.closed = closed;
    }

    void show() {
        dialog = FullScreen.dialog(activity, palette);
        context = dialog.getContext();
        TextView back = ScreenParts.backButton(context, this::dismiss);
        back.setTextColor(palette.link);
        TextView title = ScreenParts.text(context, CompareKeys.ENTRY_NOTE, 22, palette.ink);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        ScreenParts.heading(title);
        content = FullScreen.column(context, dialog, palette, back, title);
        ChatHeaderIcon.apply(back, ChatHeaderIcon.Icon.BACK, ScreenParts.dp(context, 48));
        line(CompareKeys.EXPLAIN);
        waiting = line("Loading\u2026");
        dialog.setOnDismissListener(d -> finished());
        FullScreen.show(dialog);
        load();
    }

    void dismiss() {
        if (dialog != null) dialog.dismiss();
        finished();
    }

    private void finished() {
        if (done) return;
        done = true;
        closed.run();
    }

    private void load() {
        Context app = activity.getApplicationContext();
        try {
            NativeInbox.execute(() -> {
                List<CompareKeys.Entry> entries = CompareKeys.entries(chat, account, read(app));
                activity.runOnUiThread(() -> draw(entries));
            });
        } catch (RejectedExecutionException busy) { draw(CompareKeys.entries(chat, account, null)); }
    }

    /** Never creates the data key: a phone without one has nothing saved, or cannot open what it has. */
    private String[] read(Context app) {
        File directory = app.getNoBackupFilesDir();
        try (NativeSessionStore.Candidate saved = NativeSessionStore.forE2eeDeviceKey(app, account).readCandidate(account)) {
            if (saved == null)
                return new File(directory, NativeE2eeKey.stateFileName(account)).exists() ? null : new String[] {""};
            byte[] key = saved.takeBytes();
            try {
                return NativeCompareKeys.keysNative(directory.getPath(), account, key, CompareKeys.ask(chat, account));
            } finally {
                Arrays.fill(key, (byte) 0);
            }
        } catch (NativeSessionStore.StoreException unreadable) {
            return null;
        }
    }

    private TextView line(String value) {
        TextView view = ScreenParts.text(context, value, 14, palette.muted);
        view.setPadding(ScreenParts.dp(context, 16), ScreenParts.dp(context, 16), ScreenParts.dp(context, 16), 0);
        content.addView(view, new LinearLayout.LayoutParams(-1, -2));
        return view;
    }

    private void draw(List<CompareKeys.Entry> entries) {
        if (done) return;
        content.removeView(waiting);
        int perRow = context.getResources().getConfiguration().fontScale > 1.3f ? 4 : 8;
        for (CompareKeys.Entry entry : entries) {
            if (entry.key == null) {
                line(entry.title);
                continue;
            }
            content.addView(ScreenParts.sectionHeading(context, entry.title, palette.muted),
                    new LinearLayout.LayoutParams(-1, -2));
            TextView key = ScreenParts.text(context, CompareKeys.rows(entry.key, perRow), 16, palette.ink);
            key.setTypeface(Typeface.MONOSPACE);
            key.setTextDirection(View.TEXT_DIRECTION_LTR);
            key.setTextIsSelectable(true);
            // A short name, so that TalkBack does not read the digits as one word.
            key.setContentDescription(entry.title + ", 32 bytes");
            key.setPadding(ScreenParts.dp(context, 16), 0, ScreenParts.dp(context, 16), 0);
            content.addView(key, new LinearLayout.LayoutParams(-1, -2));
        }
    }
}
