package android.widget;

import android.content.Context;
import android.text.Editable;
import android.text.TextWatcher;
import java.lang.reflect.Proxy;
import java.util.ArrayList;
import java.util.List;

public class EditText extends TextView {
    private final List<TextWatcher> watchers = new ArrayList<TextWatcher>();
    private CharSequence hint = "";
    private boolean singleLine;
    private int selection, end, kept = -1;
    private boolean typing;
    private final List<int[]> spans = new ArrayList<>();
    private Runnable delayed;
    private int imeOptions;
    private OnEditorActionListener listener;

    public interface OnEditorActionListener {
        boolean onEditorAction(TextView view, int action, android.view.KeyEvent event);
    }

    public void setInputType(int type) {}
    public void setFilters(android.text.InputFilter[] filters) {}
    public android.view.inputmethod.InputConnection onCreateInputConnection(
            android.view.inputmethod.EditorInfo info) { return null; }
    /** The last menu item that reached the box itself. */
    public int menuForTest;
    public boolean onTextContextMenuItem(int item) { menuForTest = item; return true; }
    public void setHintTextColor(int color) {}
    public void setImeOptions(int value) { imeOptions = value; }
    public int getImeOptions() { return imeOptions; }
    public void setOnEditorActionListener(OnEditorActionListener listener) { this.listener = listener; }
    public boolean performEditorAction(int action) { return listener.onEditorAction(this, action, null); }

    public EditText(Context context) { super(context); }
    public void setHint(CharSequence value) { hint = value == null ? "" : value; }
    public CharSequence getHint() { return hint; }
    public void setSingleLine(boolean value) { singleLine = value; }
    public boolean isSingleLine() { return singleLine; }
    public void setSelection(int value) { setSelection(value, value); }
    public void setSelection(int value, int to) {
        if (Math.min(value, to) < 0 || Math.max(value, to) > getText().length()) throw new IndexOutOfBoundsException();
        selection = value;
        end = to;
    }
    public int getSelectionStart() { return selection; }
    public int getSelectionEnd() { return end; }
    public boolean postDelayed(Runnable task, long delay) {
        if (delayed != null || delay <= 0) throw new AssertionError("duplicate save or missing delay");
        delayed = task;
        return true;
    }
    public boolean removeCallbacks(Runnable task) {
        if (task == delayed) delayed = null;
        return true;
    }
    public boolean runDelayed() {
        Runnable task = delayed;
        delayed = null;
        if (task != null) task.run();
        return task != null;
    }
    /** A keystroke: the cursor is at the end when the watchers run. */
    public void typeForTest(String value) {
        typing = true;
        try { setText(value); }
        finally { typing = false; }
    }
    /** Start and end of each span set since the text last changed. */
    public List<int[]> spansForTest() { return spans; }
    /** The delete key: the selection, or the character before the cursor. */
    public boolean dispatchKeyEvent(android.view.KeyEvent event) {
        if (event.getKeyCode() != android.view.KeyEvent.KEYCODE_DEL || event.getAction() != android.view.KeyEvent.ACTION_DOWN)
            return false;
        String text = getText().toString();
        int from = Math.min(selection, end), to = Math.max(selection, end);
        if (from == to && to > 0) from = text.offsetByCodePoints(to, -1);
        if (from == to) return true;
        kept = from;
        setText(text.substring(0, from) + text.substring(to));
        return true;
    }
    public void addTextChangedListener(TextWatcher watcher) { if (watcher != null) watchers.add(watcher); }
    @Override public void setText(CharSequence value) {
        CharSequence before = getText();
        String next = value == null ? "" : value.toString();
        List<TextWatcher> listeners = new ArrayList<>(watchers);
        for (TextWatcher watcher : listeners) {
            watcher.beforeTextChanged(before, 0, before.length(), next.length());
        }
        super.setText(next);
        spans.clear();
        selection = end = kept >= 0 ? kept : typing ? next.length() : 0;
        kept = -1;
        Editable editable = getText();
        for (TextWatcher watcher : listeners) {
            watcher.onTextChanged(editable, 0, before.length(), next.length());
        }
        for (TextWatcher watcher : listeners) watcher.afterTextChanged(editable);
    }

    @Override public Editable getText() {
        // Model text reads and replacement of an emoji selection.
        String text = super.getText().toString();
        return (Editable) Proxy.newProxyInstance(Editable.class.getClassLoader(),
                new Class<?>[] { Editable.class }, (proxy, method, args) -> {
                    if ("replace".equals(method.getName()) && args.length == 3) {
                        int to = (int) args[1], length = args[2].toString().length();
                        // The cursor behind the change stays behind it, as on a device.
                        kept = end >= to ? end + length - (to - (int) args[0]) : -1;
                        try { setText(text.substring(0,(int)args[0]) + args[2] + text.substring(to)); }
                        finally { kept = -1; }
                        return proxy;
                    }
                    if ("getSpans".equals(method.getName())) {
                        return java.lang.reflect.Array.newInstance((Class<?>) args[2], 0);
                    }
                    if ("setSpan".equals(method.getName())) {
                        spans.add(new int[] {(int) args[1], (int) args[2]});
                        return null;
                    }
                    if (method.getDeclaringClass() == CharSequence.class
                            || method.getDeclaringClass() == Object.class) {
                        return method.invoke(text, args);
                    }
                    throw new UnsupportedOperationException(method.getName());
                });
    }
}
