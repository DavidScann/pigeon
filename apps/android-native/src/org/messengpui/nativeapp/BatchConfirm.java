package org.messengpui.nativeapp;

import android.app.Activity;
import android.graphics.Bitmap;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.Switch;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;
import java.util.function.IntConsumer;

/** What the confirm for several files shows: each file with a way to take it out, and one caption for them. */
final class BatchConfirm {
    static final class Item {
        /** Where the file is kept until its turn. */
        final int position;
        final String name, mime;
        final long size;
        final boolean clean, quality;
        /** A small picture, or null. */
        final Bitmap preview;
        /** For a file too large for memory, what is copied when its turn comes; else null. */
        final Object later;
        /** Said after the size, or null. */
        final String note;

        Item(int position, String name, String mime, long size, boolean clean, Bitmap preview, Object later,
                String note) {
            this(position, name, mime, size, clean, preview, later, note, false);
        }

        Item(int position, String name, String mime, long size, boolean clean, Bitmap preview, Object later,
                String note, boolean quality) {
            this.position = position; this.name = name; this.mime = mime; this.size = size;
            this.clean = clean; this.preview = preview; this.later = later; this.note = note;
            this.quality = quality;
        }
    }

    private final List<Item> kept;
    private final ScrollView scroll;
    /** Null when none of the files takes a caption. */
    private final EditText caption;
    private final Switch quality;

    static Switch qualitySwitch(Activity activity, Palette palette) {
        Switch choice = new Switch(activity);
        choice.setText("HD quality");
        choice.setTextSize(16);
        choice.setTextColor(palette.ink);
        choice.setMinHeight(ScreenParts.dp(activity, 48));
        choice.setSwitchPadding(ScreenParts.dp(activity, 12));
        choice.setChecked(true);
        choice.setSaveEnabled(false);
        return choice;
    }

    boolean hd() { return quality.isChecked(); }

    private void showQuality() {
        boolean any = false;
        for (Item item : kept) any |= item.quality;
        quality.setVisibility(any ? View.VISIBLE : View.GONE);
        quality.setText(hd() ? "HD quality for photos" : "HD quality off · photos up to " + PhotoQuality.EDGE + " px");
    }

    /**
     * {@code skipped} files were left out for being unreadable, animated or over {@code limit} bytes.
     * {@code changed} is told how many are left after one was taken out.
     */
    BatchConfirm(Activity activity, Palette palette, List<Item> items, boolean encrypted, int skipped, long limit,
            IntConsumer changed) {
        kept = new ArrayList<>(items);
        float density = activity.getResources().getDisplayMetrics().density;
        int side = Math.round(16 * density), gap = Math.round(8 * density), square = Math.round(48 * density);
        LinearLayout column = new LinearLayout(activity);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setPadding(side, 0, side, gap);
        quality = qualitySwitch(activity, palette);
        showQuality();
        quality.setOnCheckedChangeListener((toggle, checked) -> showQuality());
        column.addView(quality, new LinearLayout.LayoutParams(-1, -2));
        for (Item item : items) {
            LinearLayout row = new LinearLayout(activity);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setPadding(0, gap / 2, 0, gap / 2);
            ImageView picture = new ImageView(activity);
            picture.setScaleType(ImageView.ScaleType.CENTER_CROP);
            if (item.preview != null) picture.setImageBitmap(item.preview);
            picture.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            row.addView(picture, new LinearLayout.LayoutParams(square, square));
            LinearLayout words = new LinearLayout(activity);
            words.setOrientation(LinearLayout.VERTICAL);
            words.setPaddingRelative(gap + gap / 2, 0, gap, 0);
            TextView name = new TextView(activity);
            name.setText(item.name);
            name.setTextSize(16);
            name.setSingleLine(true);
            name.setEllipsize(TextUtils.TruncateAt.MIDDLE);
            words.addView(name);
            boolean converted = encrypted && "image/gif".equals(item.mime);
            TextView size = new TextView(activity);
            // A video that is still to be converted has no size yet, and its note says what it was.
            size.setText((item.quality ? "Source · " : "")
                    + (item.size < 0 ? item.note : android.text.format.Formatter.formatFileSize(activity, item.size)
                    + (item.note == null ? "" : " \u00b7 " + item.note))
                    + (converted ? " \u00b7 Sent as a short video" : ""));
            size.setTextSize(14);
            words.addView(size);
            if (!item.clean && !converted) {
                TextView warning = new TextView(activity);
                warning.setText("May include location or other metadata");
                warning.setTextSize(14);
                warning.setTextColor(palette.danger);
                words.addView(warning);
            }
            row.addView(words, new LinearLayout.LayoutParams(0, -2, 1));
            Button remove = new Button(activity, null, android.R.attr.borderlessButtonStyle);
            remove.setText(NativeSendBar.DISCARD);
            remove.setTextSize(22);
            remove.setMinWidth(square);
            remove.setMinimumWidth(square);
            remove.setContentDescription("Remove " + item.name);
            remove.setOnClickListener(v -> {
                if (!kept.remove(item)) return;
                column.removeView(row);
                showQuality();
                changed.accept(kept.size());
            });
            row.addView(remove, new LinearLayout.LayoutParams(square, square));
            column.addView(row, new LinearLayout.LayoutParams(-1, -2));
        }
        if (skipped > 0) {
            TextView left = new TextView(activity);
            left.setText("Skipped " + skipped + " (unreadable, animated over 8 MB, or over "
                    + limit / 1_000_000 + " MB).");
            left.setTextSize(14);
            left.setPadding(0, gap, 0, 0);
            column.addView(left);
        }
        if (captioned() < 0) caption = null;
        else {
            caption = ForwardSheet.captionField(activity, null, "");
            caption.setHint("Caption for the first photo or video");
            column.addView(caption, new LinearLayout.LayoutParams(-1, -2));
        }
        scroll = new ScrollView(activity);
        scroll.addView(column);
    }

    View view() { return scroll; }

    /** The files left, in the order they will go. */
    List<Item> kept() { return new ArrayList<>(kept); }

    /** Which of {@link #kept} the caption goes with, or -1. */
    int captioned() {
        for (int i = 0; i < kept.size(); i++) if (NativeSendFlow.File.supportsCaption(kept.get(i).mime)) return i;
        return -1;
    }

    /** The caption, empty for none, or null when it has to be corrected first. */
    String words() {
        String words = ForwardSheet.captionText(caption);
        if (words != null && !words.isEmpty() && captioned() < 0) {
            caption.setError("None of these files can carry a caption. Clear it to send.");
            return null;
        }
        return words;
    }

    static String title(int count, boolean encrypted) {
        return "Send " + (count == 1 ? "1 file" : count + " files")
                + (encrypted ? "?" : " without end-to-end encryption?");
    }
}
