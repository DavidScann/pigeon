package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.Outline;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.InsetDrawable;
import android.text.TextUtils;
import android.text.format.Formatter;
import android.view.Gravity;
import android.view.View;
import android.view.ViewOutlineProvider;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.List;

/**
 * What was picked for the open chat, small, above its message box: the text in the box goes with it. A tap opens
 * one over the whole screen and its ✕ takes it out. The files are {@link MediaSends}'s, so they stay when the chat
 * is left or the phone turned. Main thread.
 */
final class HeldRow extends LinearLayout implements NativeSendBar.Carried {
    interface Host {
        List<MediaSends.Item> held(String thread);
        /** Sends all of them: null when refused, else the words that none of them could carry. */
        String send(String thread, List<MediaSends.Item> items, String words);
        void open(String thread, MediaSends.Item item);
    }

    private static final int SIDE_DP = 72, FILE_DP = 168, SCRIM = 0xB3000000;

    private final Host host;
    private final LinearLayout shelf;
    private final HorizontalScrollView scroll;
    private final TextView note;
    private Runnable changed = () -> { };
    private String thread;
    private int ground, ink, quiet;

    HeldRow(Context context, Palette palette, Host host) {
        super(context);
        this.host = host;
        setOrientation(VERTICAL);
        shelf = new LinearLayout(context);
        shelf.setPadding(dp(16), dp(8), dp(8), 0);
        scroll = new HorizontalScrollView(context);
        scroll.setHorizontalScrollBarEnabled(false);
        scroll.addView(shelf);
        addView(scroll, new LayoutParams(-1, -2));
        note = new TextView(context);
        note.setTextSize(12);
        note.setText(WebChatTools.METADATA_WARNING);
        note.setPadding(dp(16), dp(4), dp(16), 0);
        addView(note, new LayoutParams(-1, -2));
        wear(palette.surface, palette.ink, palette.muted);
        setVisibility(GONE);
    }

    @Override public View view() { return this; }

    @Override public void onChanged(Runnable listener) { changed = listener; }

    @Override public boolean any() { return thread != null && !host.held(thread).isEmpty(); }

    @Override public String send(String words) {
        String sent = host.send(thread, host.held(thread), words);
        if (sent != null) refresh();
        return sent;
    }

    @Override public void shows(String thread) {
        if (TextUtils.equals(thread, this.thread)) return;
        this.thread = thread;
        fill();
    }

    @Override public void wear(int ground, int ink, int quiet) {
        this.ground = ground; this.ink = ink; this.quiet = quiet;
        note.setTextColor(quiet);
        fill();
    }

    /** Draws it afresh after something was added, taken out, looked at or edited. */
    void refresh() {
        fill();
        changed.run();
    }

    /** Brings the last one into view. */
    void showNewest() { scroll.post(() -> scroll.fullScroll(FOCUS_RIGHT)); }

    private void fill() {
        shelf.removeAllViews();
        boolean unclean = false;
        if (thread != null) for (MediaSends.Item item : host.held(thread)) {
            unclean |= item.look != null && !item.look.clean;
            shelf.addView(tile(item));
        }
        note.setVisibility(unclean ? VISIBLE : GONE);
        setVisibility(shelf.getChildCount() == 0 ? GONE : VISIBLE);
    }

    private View tile(MediaSends.Item item) {
        Context context = getContext();
        MediaSends.Look look = item.look;
        Bitmap small = look == null ? null : look.picture;
        boolean film = look != null && look.video(), file = look != null && small == null;
        FrameLayout tile = new FrameLayout(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(ground);
        shape.setCornerRadius(dp(12));
        tile.setBackground(shape);
        tile.setOutlineProvider(new ViewOutlineProvider() {
            @Override public void getOutline(View view, Outline outline) {
                outline.setRoundRect(0, 0, view.getWidth(), view.getHeight(), dp(12));
            }
        });
        tile.setClipToOutline(true);
        LayoutParams place = new LayoutParams(dp(file ? FILE_DP : SIDE_DP), dp(SIDE_DP));
        place.setMarginEnd(dp(8));
        tile.setLayoutParams(place);
        String name = film ? "Video" : small != null ? "Photo" : look == null ? "File" : look.title;
        if (file) {
            TextView words = label(context, look.title + (look.size > 0
                    ? "\n" + Formatter.formatFileSize(context, look.size) : ""), 14, ink);
            words.setMaxLines(3);
            words.setEllipsize(TextUtils.TruncateAt.END);
            words.setPadding(dp(12), 0, dp(36), 0);
            tile.addView(words, new FrameLayout.LayoutParams(-1, -2, Gravity.CENTER_VERTICAL));
        } else {
            ImageView picture = new ImageView(context);
            picture.setScaleType(ImageView.ScaleType.CENTER_CROP);
            picture.setImageBitmap(small);
            tile.addView(picture, new FrameLayout.LayoutParams(-1, -1));
        }
        String mark = item.once ? "1\u00d7" : film && small != null
                ? "\u25b6 " + (look.millis > 0 ? VoiceRecorder.elapsed(look.millis) : "") : "";
        if (!mark.isEmpty()) {
            TextView foot = label(context, mark, 12, Color.WHITE);
            foot.setPadding(dp(4), 0, dp(4), 0);
            foot.setBackground(round(8));
            FrameLayout.LayoutParams low = new FrameLayout.LayoutParams(-2, -2, Gravity.BOTTOM | Gravity.START);
            low.setMargins(dp(4), 0, 0, dp(4));
            tile.addView(foot, low);
        }
        tile.setContentDescription(name + (item.once ? ", view once" : "") + ". Open");
        tile.setOnClickListener(v -> host.open(thread, item));
        TextView out = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        out.setText("\u2715");
        out.setTextSize(12);
        out.setTextColor(Color.WHITE);
        out.setGravity(Gravity.CENTER);
        out.setContentDescription("Remove " + name);
        // 24 dp to see, 32 to touch: more would take the middle of the tile, which opens it.
        out.setBackground(new InsetDrawable(round(12), dp(4), dp(4), dp(4), dp(4)));
        out.setOnClickListener(v -> {
            if (thread == null || !host.held(thread).remove(item)) return;
            item.close();
            refresh();
        });
        tile.addView(out, new FrameLayout.LayoutParams(dp(32), dp(32), Gravity.TOP | Gravity.END));
        return tile;
    }

    private static TextView label(Context context, String words, int size, int color) {
        TextView view = new TextView(context);
        view.setText(words);
        view.setTextSize(size);
        view.setTextColor(color);
        view.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        return view;
    }

    private GradientDrawable round(int radius) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(SCRIM);
        shape.setCornerRadius(dp(radius));
        return shape;
    }

    private int dp(int value) { return ScreenParts.dp(getContext(), value); }
}
