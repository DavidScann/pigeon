package android.widget;

import android.content.Context;
import android.graphics.Typeface;
import android.text.TextUtils;
import android.view.View;
import android.view.MotionEvent;

public class TextView extends View {
    private CharSequence text = "";
    private int color;
    private int gravity;
    private int maxLines = Integer.MAX_VALUE;
    private float textSize;
    private Typeface typeface;
    private boolean selectable;
    private boolean includeFontPadding = true;
    private TextUtils.TruncateAt ellipsize;

    public TextView(Context context) { super(context); }
    public void setText(CharSequence value) { text = value == null ? "" : value; }
    public CharSequence getText() { return text; }
    public void setTextColor(int value) { color = value; }
    public int getCurrentTextColor() { return color; }
    public void setTextSize(float value) { textSize = value; }
    public void setTextSize(int unit, float value) { textSize = value; }
    public float getTextSize() { return textSize; }
    public void setTypeface(Typeface value) { typeface = value; }
    public Typeface getTypeface() { return typeface; }
    public void setGravity(int value) { gravity = value; }
    public int getGravity() { return gravity; }
    public void setMaxLines(int value) { maxLines = value; }
    public int getMaxLines() { return maxLines; }
    public void setEllipsize(TextUtils.TruncateAt value) { ellipsize = value; }
    public TextUtils.TruncateAt getEllipsize() { return ellipsize; }
    public void setTextIsSelectable(boolean value) { selectable = value; }
    public boolean isTextSelectable() { return selectable; }
    private boolean selection;
    private boolean focused;
    @Override public boolean hasFocus() { return focused; }
    public boolean requestFocus() { focused = true; return true; }
    @Override public void clearFocus() { focused = false; }
    public boolean onTouchEvent(MotionEvent event) {
        if (event.getActionMasked() != MotionEvent.ACTION_UP) return true;
        if (selectable && !focused) return requestFocus();
        return performClick();
    }
    public void setHasSelectionForTest(boolean value) { selection = value; }
    public boolean hasSelection() { return selection; }
    public void setIncludeFontPadding(boolean value) { includeFontPadding = value; }
    public boolean getIncludeFontPadding() { return includeFontPadding; }
    public void setMaxWidth(int value) {}
}
