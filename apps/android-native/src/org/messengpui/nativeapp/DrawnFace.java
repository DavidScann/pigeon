package org.messengpui.nativeapp;

import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.text.Spannable;
import android.text.SpannableString;
import android.text.Spanned;
import android.text.style.ReplacementSpan;

/**
 * ":3" and ":v" drawn as the faces Facebook has for them on the web. The text stays as it is, for copying and for
 * others. Unicode has no such faces, so they are drawn here, on a square of 64 units.
 */
final class DrawnFace extends ReplacementSpan {
    /** How long each is. */
    private static final int LENGTH = 2;
    private static final int EDGE = 0xFFF2B632, SKIN = 0xFFFFD766, FEATURES = 0xFF2B3440;
    /** Its side by the size of the text, as wide as an emoji. */
    private static final float SIDE = 1.2f;

    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);

    private DrawnFace() {}

    /** One of them and nothing else, which is shown large. */
    static boolean alone(String text) {
        String words = text == null ? "" : text.trim();
        return words.equals(":3") || words.equalsIgnoreCase(":v");
    }

    /** The text with a face over each one that stands by itself; the same text where there is none. */
    static CharSequence marked(CharSequence text) {
        String words = text == null ? "" : text.toString();
        if (!words.contains(":3") && !words.contains(":v") && !words.contains(":V")) return text;
        int[] places = NativeWords.drawnNative(words);
        if (places == null || places.length == 0) return text;
        Spannable marked = new SpannableString(text);
        for (int at : places) marked.setSpan(new DrawnFace(), at, at + LENGTH, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        return marked;
    }

    @Override public int getSize(Paint text, CharSequence words, int start, int end, Paint.FontMetricsInt metrics) {
        if (metrics != null) text.getFontMetricsInt(metrics);
        return Math.round(text.getTextSize() * SIDE);
    }

    @Override public void draw(Canvas canvas, CharSequence words, int start, int end, float x, int top, int y, int bottom, Paint text) {
        float side = text.getTextSize() * SIDE, unit = side / 64;
        float left = x, over = y + (text.ascent() + text.descent()) / 2 - side / 2;
        paint.setStyle(Paint.Style.FILL);
        if (words.charAt(start + 1) != '3') {
            open(canvas, left, over, unit);
            return;
        }
        paint.setColor(EDGE);
        canvas.drawCircle(left + 32 * unit, over + 32 * unit, 31 * unit, paint);
        paint.setColor(SKIN);
        canvas.drawCircle(left + 32 * unit, over + 29.5f * unit, 28.5f * unit, paint);
        paint.setColor(FEATURES);
        for (int eye : new int[] {18, 46}) {
            canvas.drawRoundRect(left + (eye - 4.5f) * unit, over + 17 * unit, left + (eye + 4.5f) * unit, over + 30 * unit,
                    4.5f * unit, 6.5f * unit, paint);
        }
        paint.setStyle(Paint.Style.STROKE);
        paint.setStrokeWidth(3.4f * unit);
        paint.setStrokeCap(Paint.Cap.ROUND);
        paint.setStrokeJoin(Paint.Join.ROUND);
        Path mouth = new Path();
        mouth.moveTo(left + 18 * unit, over + 38 * unit);
        mouth.cubicTo(left + 18 * unit, over + 52 * unit, left + 32 * unit, over + 52 * unit, left + 32 * unit, over + 41 * unit);
        mouth.cubicTo(left + 32 * unit, over + 52 * unit, left + 46 * unit, over + 52 * unit, left + 46 * unit, over + 38 * unit);
        canvas.drawPath(mouth, paint);
    }

    /** Seen from the side, with its mouth wide open. */
    private void open(Canvas canvas, float left, float over, float unit) {
        paint.setColor(EDGE);
        wedge(canvas, left + 32 * unit, over + 32 * unit, 31 * unit);
        paint.setColor(SKIN);
        wedge(canvas, left + 31 * unit, over + 30 * unit, 28.5f * unit);
        paint.setColor(FEATURES);
        canvas.drawCircle(left + 15.5f * unit, over + 27 * unit, 4.5f * unit, paint);
        canvas.drawCircle(left + 31 * unit, over + 15.5f * unit, 4.5f * unit, paint);
    }

    private void wedge(Canvas canvas, float x, float y, float radius) {
        canvas.drawArc(x - radius, y - radius, x + radius, y + radius, 28, 296, true, paint);
    }
}
