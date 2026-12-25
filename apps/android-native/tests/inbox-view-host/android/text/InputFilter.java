package android.text;

/** Host double: the box in these tests takes any text. */
public interface InputFilter {
    CharSequence filter(CharSequence source, int start, int end, Spanned dest, int from, int to);

    class LengthFilter implements InputFilter {
        public LengthFilter(int max) {}
        @Override public CharSequence filter(CharSequence source, int start, int end, Spanned dest, int from, int to) {
            return null;
        }
    }
}
