package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.graphics.Typeface;
import android.os.Handler;
import android.os.Looper;
import android.view.WindowManager;
import android.widget.LinearLayout;
import android.widget.TextView;

/** "Restore chat history", full screen over Settings. The PIN is never logged, saved or in a screenshot. */
final class RestoreScreen {
    private static final long LOOK_AGAIN_MS = 500, IDLE_MS = 2_000;

    private final Activity activity;
    private final Palette palette;
    private final Runnable closed;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable look = this::look;
    private Dialog dialog;
    private AlertDialog question;
    private RestoreView view;
    private boolean done;

    RestoreScreen(Activity activity, Palette palette, Runnable closed) {
        this.activity = activity;
        this.palette = palette;
        this.closed = closed;
    }

    void show() {
        dialog = FullScreen.dialog(activity, palette);
        TextView back = ScreenParts.backButton(activity, this::dismiss);
        back.setTextColor(palette.link);
        TextView title = ScreenParts.text(activity, RestoreHistory.TITLE, 22, palette.ink);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        ScreenParts.heading(title);
        LinearLayout content = FullScreen.column(activity, dialog, palette, back, title);
        ChatHeaderIcon.apply(back, ChatHeaderIcon.Icon.BACK, ScreenParts.dp(activity, 48));
        dialog.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        view = new RestoreView(content, palette, new RestoreView.Host() {
            @Override public String[] state() {
                long handle = MessengerSyncState.get().handle;
                return handle == 0 ? null : NativeRestore.stateNative(handle);
            }

            @Override public boolean start(int step, byte[] pin) {
                long handle = MessengerSyncState.get().handle;
                boolean started = handle != 0 && !MessengerSyncState.signingOut
                        && NativeRestore.startNative(handle, step, pin);
                main.removeCallbacks(look);
                main.postDelayed(look, LOOK_AGAIN_MS);
                return started;
            }

            @Override public void ask(String title, String message, Runnable confirmed) {
                if (done || question != null && question.isShowing()) return;
                question = new ChatQuestion(activity).setTitle(title).setMessage(message)
                        .setNegativeButton("Cancel", null)
                        .setPositiveButton("Restore now", (d, which) -> { if (!done) confirmed.run(); }).show();
            }
        });
        dialog.setOnDismissListener(d -> finished());
        FullScreen.show(dialog);
        view.open();
        main.removeCallbacks(look);
        main.postDelayed(look, LOOK_AGAIN_MS);
    }

    private void look() {
        if (done) return;
        main.postDelayed(look, view.refresh() ? LOOK_AGAIN_MS : IDLE_MS);
    }

    void dismiss() {
        if (dialog != null) dialog.dismiss();
        finished();
    }

    private void finished() {
        if (done) return;
        done = true;
        main.removeCallbacks(look);
        if (view != null) view.clear();
        if (question != null) question.dismiss();
        closed.run();
    }
}
