package org.messengpui.nativeapp;

import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.text.Spannable;
import android.text.SpannableString;
import android.text.Spanned;
import android.text.style.ReplacementSpan;

/**
 * ":3" drawn as the face Messenger has for it on the web. The text stays ":3", for copying and for others. Unicode
 * has no such face, so it is drawn here, on a square of 64 units.
 */
final class CatFace extends ReplacementSpan {
    private static final String CAT = ":3";
    private static final int EDGE = 0xFFF2B632, SKIN = 0xFFFFD766, FEATURES = 0xFF2B3440;
    /** Its side by the size of the text, as wide as an emoji. */
    private static final float SIDE = 1.2f;

    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);

    private CatFace() {}

    /** ":3" and nothing else, which is shown large. */
    static boolean alone(String text) { return text != null && CAT.equals(text.trim()); }

    /** The text with a face over each ":3" that stands by itself; the same text where there is none. */
    static CharSequence marked(CharSequence text) {
        String words = text == null ? "" : text.toString();
        if (!words.contains(CAT)) return text;
        int[] cats = NativeWords.catsNative(words);
        if (cats == null || cats.length == 0) return text;
        Spannable marked = new SpannableString(text);
        for (int at : cats) marked.setSpan(new CatFace(), at, at + CAT.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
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
}
