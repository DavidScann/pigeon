package android.text;

import java.util.ArrayList;
import java.util.List;

/** Text and the spans put on it, for reading them back. */
public class SpannableString implements Spannable {
    private final String text;
    /** Start, end and span of each. */
    public final List<Object[]> spans = new ArrayList<>();

    public SpannableString(CharSequence text) { this.text = text.toString(); }

    @Override public void setSpan(Object what, int start, int end, int flags) { spans.add(new Object[] {start, end, what}); }
    @Override public void removeSpan(Object what) { spans.removeIf(span -> span[2] == what); }
    @Override public <T> T[] getSpans(int start, int end, Class<T> type) { throw new UnsupportedOperationException(); }
    @Override public int getSpanStart(Object tag) { throw new UnsupportedOperationException(); }
    @Override public int getSpanEnd(Object tag) { throw new UnsupportedOperationException(); }
    @Override public int getSpanFlags(Object tag) { throw new UnsupportedOperationException(); }
    @Override public int nextSpanTransition(int start, int limit, Class type) { throw new UnsupportedOperationException(); }
    @Override public int length() { return text.length(); }
    @Override public char charAt(int index) { return text.charAt(index); }
    @Override public CharSequence subSequence(int start, int end) { return text.substring(start, end); }
    @Override public String toString() { return text; }
}
