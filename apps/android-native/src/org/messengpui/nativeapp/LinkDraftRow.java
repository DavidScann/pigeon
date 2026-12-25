package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

/** The card of the link in the message box, above it, with a key that leaves it off the message. */
final class LinkDraftRow extends LinearLayout {
    /** How long a link must stand still. A pasted one is whole at once; a typed one grows. */
    static final int PAUSE_MS = 500;

    private final NativeInboxView.Features features;
    private final ImageView picture;
    private final TextView title, description, host;
    final TextView leave;
    private final Runnable ask = this::ask;
    /** The link in the box, the one whose card was taken off, and the card shown. */
    private String link, left;
    private LinkDraft.Card card;

    LinkDraftRow(Context context, float density, Palette palette, NativeInboxView.Features features, TextView leave) {
        super(context);
        this.features = features;
        this.leave = leave;
        int side = Math.round(16 * density), gap = Math.round(8 * density), edge = Math.round(56 * density);
        setGravity(Gravity.CENTER_VERTICAL);
        setPadding(side, gap, Math.round(4 * density), gap);
        picture = new ImageView(context);
        picture.setScaleType(ImageView.ScaleType.CENTER_CROP);
        GradientDrawable corner = new GradientDrawable();
        corner.setCornerRadius(gap);
        picture.setBackground(corner);
        picture.setClipToOutline(true);
        LayoutParams square = new LayoutParams(edge, edge);
        square.setMarginEnd(side);
        addView(picture, square);
        LinearLayout words = new LinearLayout(context);
        words.setOrientation(VERTICAL);
        title = line(context, words, 14);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        description = line(context, words, 14);
        host = line(context, words, 12);
        host.setEllipsize(TextUtils.TruncateAt.START);
        addView(words, new LayoutParams(0, -2, 1));
        leave.setOnClickListener(v -> {
            left = link;
            drop();
        });
        addView(leave, new LayoutParams(Math.round(48 * density), Math.round(48 * density)));
        wear(palette.surface, palette.ink, palette.muted);
        setVisibility(GONE);
    }

    private static TextView line(Context context, LinearLayout into, int size) {
        TextView text = new TextView(context);
        text.setTextSize(size);
        text.setMaxLines(1);
        text.setEllipsize(TextUtils.TruncateAt.END);
        into.addView(text, new LayoutParams(-1, -2));
        return text;
    }

    void wear(int ground, int ink, int quiet) {
        setBackgroundColor(ground);
        title.setTextColor(ink);
        description.setTextColor(quiet);
        host.setTextColor(quiet);
    }

    /** What stands in the box now, or null when no card goes with it. */
    void text(String text) {
        String next = LinkDraft.first(text);
        if (next == null) left = null;
        if (next == null ? link == null : next.equals(link)) return;
        link = next;
        drop();
        removeCallbacks(ask);
        if (link != null && !link.equals(left)) postDelayed(ask, PAUSE_MS);
    }

    private void ask() {
        final String asked = link;
        if (asked == null || asked.equals(left)) return;
        features.linkCard(asked, () -> asked.equals(link) && !asked.equals(left), this::show);
    }

    private void show(LinkDraft.Card found) {
        card = found;
        title.setText(found.title);
        put(description, found.description);
        put(host, found.host);
        Bitmap shown = found.jpeg == null ? null : BitmapFactory.decodeByteArray(found.jpeg, 0, found.jpeg.length);
        picture.setImageBitmap(shown);
        picture.setVisibility(shown == null ? GONE : VISIBLE);
        setVisibility(VISIBLE);
    }

    private static void put(TextView view, String text) {
        view.setText(text);
        view.setVisibility(text.isEmpty() ? View.GONE : View.VISIBLE);
    }

    private void drop() {
        card = null;
        picture.setImageBitmap(null);
        setVisibility(GONE);
    }

    /** The card that goes with the text in the box, or null. */
    LinkDraft.Card card() { return card; }
}
