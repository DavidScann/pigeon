package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.drawable.BitmapDrawable;
import android.widget.ImageView;

/**
 * Copying, sharing and showing a group's invite link, each only from a tap. The link is what Messenger's
 * row said; anyone who has it can ask to join. Nothing is fetched and the link is never logged.
 */
final class InviteLink {
    private InviteLink() {}

    /** Pixels for each module of the drawn code, and the blank modules a camera needs around it. */
    private static final int SCALE = 8, QUIET = 4;

    /** False when the phone has no clipboard. */
    static boolean copy(Context context, String link) { return copy(context, link, "Invite link"); }

    /** As above, for another of Messenger's links, under its own clipboard label. */
    static boolean copy(Context context, String link, String label) {
        ClipboardManager clipboard = (ClipboardManager) context.getSystemService(Context.CLIPBOARD_SERVICE);
        if (clipboard == null || link.isEmpty()) return false;
        try {
            clipboard.setPrimaryClip(ClipData.newPlainText(label, link));
            return true;
        } catch (RuntimeException refused) {
            return false;
        }
    }

    /** False when no app takes text. */
    static boolean share(Activity activity, String link) {
        if (link.isEmpty()) return false;
        Intent send = new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, link);
        try {
            activity.startActivity(Intent.createChooser(send, ChatDetails.SHARE_INVITE));
            return true;
        } catch (RuntimeException unavailable) {
            return false;
        }
    }

    /** The code, black on white in either theme, or null when the link is too long for one. */
    static ImageView code(Context context, String link) {
        return code(context, link, "QR code of the group\u2019s invite link");
    }

    /** As above, saying {@code spoken} what the code holds. */
    static ImageView code(Context context, String link, String spoken) {
        boolean[][] modules = QrCode.encode(link.getBytes(java.nio.charset.StandardCharsets.UTF_8));
        if (modules == null) return null;
        int side = (modules.length + 2 * QUIET) * SCALE;
        int[] pixels = new int[side * side];
        for (int y = 0; y < side; y++) {
            for (int x = 0; x < side; x++) {
                int row = y / SCALE - QUIET, column = x / SCALE - QUIET;
                boolean dark = row >= 0 && column >= 0 && row < modules.length && column < modules.length
                        && modules[row][column];
                pixels[y * side + x] = dark ? Color.BLACK : Color.WHITE;
            }
        }
        BitmapDrawable drawn = new BitmapDrawable(context.getResources(),
                Bitmap.createBitmap(pixels, side, side, Bitmap.Config.RGB_565));
        // Smoothing would blur the edges a camera looks for.
        drawn.setFilterBitmap(false);
        ImageView view = new ImageView(context);
        view.setImageDrawable(drawn);
        view.setAdjustViewBounds(true);
        view.setScaleType(ImageView.ScaleType.FIT_CENTER);
        view.setBackgroundColor(Color.WHITE);
        view.setContentDescription(spoken);
        return view;
    }
}
