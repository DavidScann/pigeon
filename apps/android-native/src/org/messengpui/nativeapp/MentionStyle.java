package org.messengpui.nativeapp;

import android.graphics.Typeface;
import android.text.Spannable;
import android.text.SpannableString;
import android.text.Spanned;
import android.text.style.StyleSpan;

/** How a mention looks, in a bubble and in the composer. Its own class, so it can be told apart. */
final class MentionStyle extends StyleSpan {
    private MentionStyle() { super(Typeface.BOLD); }

    /** A copy of {@code text} with each offset and length pair that lies inside its first {@code end} units in bold. */
    static CharSequence marked(CharSequence text, int end, int[] pairs) {
        SpannableString styled = new SpannableString(text);
        for (int i = 0; i + 1 < pairs.length; i += 2) {
            int from = pairs[i], length = pairs[i + 1];
            if (from >= 0 && length > 0 && length <= Math.min(end, styled.length()) - from) mark(styled, from, from + length);
        }
        return styled;
    }

    /** Replaces the mention styling of the composer's text. */
    static void restyle(Spannable text, java.util.List<Mentions.Span> spans) {
        for (MentionStyle old : text.getSpans(0, text.length(), MentionStyle.class)) text.removeSpan(old);
        for (Mentions.Span span : spans) if (span.end() <= text.length()) mark(text, span.start, span.end());
    }

    private static void mark(Spannable text, int from, int to) {
        text.setSpan(new MentionStyle(), from, to, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
    }
}
