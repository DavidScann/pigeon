package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.text.TextUtils;
import android.view.View;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

/**
 * A card under a message: picture, title, subtitle and the host that a tap opens. Plain text only, and
 * showing it contacts nobody: the picture comes from whoever fills {@link #picture}.
 */
final class LinkCardView extends LinearLayout {
    final ImageView picture;
    final TextView title, subtitle, host, more;
    private final GradientDrawable box = new GradientDrawable();

    LinkCardView(Context context, float density) {
        super(context);
        setOrientation(VERTICAL);
        box.setCornerRadius(16 * density);
        setBackground(box);
        setClipToOutline(true);
        int side = Math.round(12 * density), edge = Math.round(8 * density), width = Math.round(260 * density);
        setPadding(0, 0, 0, edge);
        picture = new ImageView(context);
        picture.setScaleType(ImageView.ScaleType.CENTER_CROP);
        picture.setVisibility(View.GONE);
        addView(picture, new LayoutParams(width, Math.round(136 * density)));
        title = line(context, 14, 2, side, width);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        title.setPadding(side, edge, side, 0);
        subtitle = line(context, 14, 2, side, width);
        host = line(context, 12, 1, side, width);
        // The end of a long host name is the part that says whose it is.
        host.setEllipsize(TextUtils.TruncateAt.START);
        more = line(context, 12, 1, side, width);
    }

    private TextView line(Context context, int size, int lines, int side, int width) {
        TextView text = new TextView(context);
        text.setTextSize(size);
        text.setMaxLines(lines);
        text.setEllipsize(TextUtils.TruncateAt.END);
        text.setPadding(side, side / 7, side, 0);
        addView(text, new LayoutParams(width, -2));
        return text;
    }

    void bind(LinkCard card, int background, int ink, int secondary) {
        box.setColor(background);
        show(title, card.title.isEmpty() ? card.label() : card.title, ink);
        show(subtitle, card.subtitle, secondary);
        show(host, card.host, secondary);
        show(more, card.more(), secondary);
        setContentDescription(card.describe());
    }

    private static void show(TextView view, String text, int color) {
        view.setVisibility(text.isEmpty() ? View.GONE : View.VISIBLE);
        view.setText(text);
        view.setTextColor(color);
    }

    @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
}
