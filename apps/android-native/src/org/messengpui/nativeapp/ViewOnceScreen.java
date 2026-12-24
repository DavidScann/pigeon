package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.graphics.Color;
import android.graphics.drawable.Animatable;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.view.Gravity;
import android.view.Window;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.ImageView;
import java.util.Arrays;

/**
 * One view-once photo or video over the whole window, from memory only. The window refuses screenshots and
 * screen recording and offers nothing but closing: no save, share, forward, copy or reply with the picture.
 */
final class ViewOnceScreen {
    private ViewOnceScreen() {}

    /**
     * Shows {@code picture}, or where it is null plays {@code bytes} as a video. The bytes are wiped when it is
     * closed, and {@code closed} runs then.
     */
    static Dialog show(Activity activity, byte[] bytes, Drawable picture, Runnable closed) {
        Dialog dialog = new Dialog(activity, android.R.style.Theme_Material_NoActionBar);
        Window window = dialog.getWindow();
        LockGate.guard(window);
        // With app lock on or off: set before the window is on screen, after the guard, which clears it.
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        window.setBackgroundDrawable(new ColorDrawable(Color.BLACK));
        FrameLayout root = new FrameLayout(activity);
        root.setBackgroundColor(Color.BLACK);
        root.setFitsSystemWindows(true);
        ChatPlayer player = picture == null ? new ChatPlayer(activity, bytes, true, false) : null;
        if (player != null) {
            root.addView(player, new FrameLayout.LayoutParams(-1, -1, Gravity.CENTER));
        } else {
            ImageView image = new ImageView(activity);
            image.setScaleType(ImageView.ScaleType.FIT_CENTER);
            image.setImageDrawable(picture);
            image.setContentDescription("View once photo");
            if (picture instanceof Animatable) ((Animatable) picture).start();
            root.addView(image, new FrameLayout.LayoutParams(-1, -1));
        }
        Button close = new Button(activity);
        close.setText("Close");
        close.setOnClickListener(view -> dialog.dismiss());
        root.addView(close, new FrameLayout.LayoutParams(-2, ScreenParts.dp(activity, 48), Gravity.TOP | Gravity.START));
        dialog.setContentView(root);
        dialog.setOnDismissListener(d -> {
            if (player != null) player.release();
            Arrays.fill(bytes, (byte) 0);
            closed.run();
        });
        dialog.show();
        window.setLayout(-1, -1);
        return dialog;
    }
}
