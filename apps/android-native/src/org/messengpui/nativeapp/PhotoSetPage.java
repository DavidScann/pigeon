package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.graphics.Typeface;
import android.view.Gravity;
import android.view.View;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

/** All the pictures of a pile, two beside each other, each in its own shape. A tap opens the viewer on one. */
final class PhotoSetPage {
    /** Shows a picture in a view, no wider than this many pixels. */
    interface Pictures {
        boolean show(ImageView view, NativeInbox.Message row, int width);
        void drop(ImageView view);
    }

    /** One of them: its longer side fills its half, and it is never narrower than three to four. */
    static final class Picture extends NativeInboxAdapter.PreviewImage {
        private final int longer;

        Picture(Context context, int longer) {
            super(context);
            this.longer = longer;
        }

        /** Of a picture this large, or 0 by 0 when that is not known. */
        int[] box(int width, int height) {
            if (width <= 0 || height <= 0) return new int[] {longer, longer};
            int least = longer * 3 / 4;
            return width >= height ? new int[] {longer, Math.max(least, (int) ((long) longer * height / width))}
                    : new int[] {Math.max(least, (int) ((long) longer * width / height)), longer};
        }

        @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
    }

    private static final int SIDE_DP = 16, GAP_DP = 16, WIDEST_DP = 260;

    private final Dialog dialog;
    private final List<ImageView> views = new ArrayList<>();

    PhotoSetPage(Activity activity, Palette palette, List<NativeInbox.Message> set, Pictures pictures,
            Consumer<NativeInbox.Message> open, Runnable closed) {
        dialog = FullScreen.dialog(activity, palette);
        Context context = dialog.getContext();
        TextView title = ScreenParts.text(context, PhotoGridRow.counted(set), 22, palette.ink);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        ScreenParts.heading(title);
        TextView back = ScreenParts.backButton(context, this::dismiss);
        back.setTextColor(palette.link);
        LinearLayout column = FullScreen.column(context, dialog, palette, back, title);
        ChatHeaderIcon.apply(back, ChatHeaderIcon.Icon.BACK, ScreenParts.dp(context, 48));
        int side = ScreenParts.dp(context, SIDE_DP), gap = ScreenParts.dp(context, GAP_DP);
        int across = (activity.getResources().getDisplayMetrics().widthPixels - 2 * side - gap) / 2;
        int width = Math.min(across, ScreenParts.dp(context, WIDEST_DP));
        LinearLayout pair = null;
        for (int i = 0; i < set.size(); i++) {
            NativeInbox.Message row = set.get(i);
            if (i % 2 == 0) {
                pair = new LinearLayout(context);
                pair.setGravity(Gravity.CENTER_VERTICAL);
                pair.setPaddingRelative(side, gap / 2, side, gap / 2);
                column.addView(pair, new LinearLayout.LayoutParams(-1, -2));
            }
            Picture picture = new Picture(context, width);
            picture.setContentDescription((row.kind == NativeInbox.KIND_VIDEO ? "Video " : "Photo ") + (i + 1) + " of "
                    + set.size());
            picture.setOnClickListener(view -> open.accept(row));
            FrameLayout place = new FrameLayout(context);
            place.addView(picture, new FrameLayout.LayoutParams(width, width, Gravity.CENTER));
            LinearLayout.LayoutParams half = new LinearLayout.LayoutParams(0, -2, 1);
            if (i % 2 == 1) half.setMarginStart(gap);
            pair.addView(place, half);
            pictures.show(picture, row, width);
            views.add(picture);
        }
        if (set.size() % 2 == 1) {
            LinearLayout.LayoutParams half = new LinearLayout.LayoutParams(0, 1, 1);
            half.setMarginStart(gap);
            pair.addView(new View(context), half);
        }
        dialog.setOnDismissListener(gone -> {
            for (ImageView view : views) pictures.drop(view);
            closed.run();
        });
        FullScreen.show(dialog);
    }

    void dismiss() { dialog.dismiss(); }
}
