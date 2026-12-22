package android.view;

import android.content.Context;
import android.graphics.drawable.Drawable;
import android.view.accessibility.AccessibilityNodeInfo;

public class View {
    public static final int LAYOUT_DIRECTION_RTL = 1;
    private float translationX;
    private int direction;
    public void setLayoutDirection(int direction) { this.direction = direction; }
    public int getLayoutDirection() { return direction; }
    public void setTranslationX(float x) { translationX = x; }
    public float getTranslationX() { return translationX; }
    public int getLeft() { return 0; }
    public int getRight() { return 240; }
    public static final int VISIBLE = 0;
    public static final int INVISIBLE = 4;
    public static final int GONE = 8;
    public static final int IMPORTANT_FOR_AUTOFILL_NO = 2;
    public static final int ACCESSIBILITY_LIVE_REGION_POLITE = 1;

    public interface OnClickListener { void onClick(View view); }
    public interface OnLongClickListener { boolean onLongClick(View view); }

    private Object tag;
    private CharSequence description;
    private int visibility = VISIBLE;
    private boolean enabled = true;
    private boolean clickable;
    private boolean longClickable;
    private boolean focusable;
    private boolean saveEnabled = true;
    private int autofill;
    private int top;
    private int height = 90;
    private OnClickListener click;
    private OnLongClickListener longClick;
    private ViewGroup.LayoutParams layout;
    private Drawable background;
    private int backgroundColor;

    private final Context context;
    private int minimumHeight, measuredWidthSpec;

    public View(Context context) { this.context = context; }
    public Context getContext() { return context; }
    public android.content.res.Resources getResources() { return context.getResources(); }
    public void setMinimumHeight(int value) { minimumHeight = value; }
    public int getMinimumHeight() { return minimumHeight; }
    public void setStateListAnimator(android.animation.StateListAnimator value) {}

    /** The same packing of a size and a mode as Android's. */
    public static class MeasureSpec {
        public static final int UNSPECIFIED = 0, EXACTLY = 1 << 30, AT_MOST = 2 << 30;
        public static int makeMeasureSpec(int size, int mode) { return size | mode; }
        public static int getSize(int spec) { return spec & 0x3fffffff; }
        public static int getMode(int spec) { return spec & 0xc0000000; }
    }
    private int measuredHeightSpec;
    protected void onMeasure(int width, int height) {
        measuredWidthSpec = width;
        measuredHeightSpec = height;
    }
    /** Runs a measure pass and reports the height the view's own class settled on. */
    public int heightForTest() {
        onMeasure(MeasureSpec.makeMeasureSpec(411, MeasureSpec.EXACTLY), MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED));
        return MeasureSpec.getSize(measuredHeightSpec);
    }
    /** Runs a measure pass and reports the width the view's own class was given. */
    public int measureForTest(int width, int height) {
        onMeasure(width, height);
        return measuredWidthSpec;
    }

    private Runnable later;
    public boolean postDelayed(Runnable task, long delay) {
        if (delay <= 0) throw new AssertionError("missing delay");
        later = task;
        return true;
    }
    public boolean removeCallbacks(Runnable task) {
        if (task == later) later = null;
        return true;
    }
    public boolean runDelayed() {
        Runnable task = later;
        later = null;
        if (task != null) task.run();
        return task != null;
    }

    private boolean selected;
    private Runnable posted;
    public void setSelected(boolean value) { selected = value; }
    public boolean isSelected() { return selected; }
    public void requestLayout() {}
    public boolean post(Runnable task) { posted = task; return true; }
    public void runPosted() { Runnable task = posted; posted = null; if (task != null) task.run(); }

    public void setTag(Object value) { tag = value; }
    public Object getTag() { return tag; }
    public void setLayoutParams(ViewGroup.LayoutParams value) { layout = value; }
    public ViewGroup.LayoutParams getLayoutParams() { return layout; }
    public static final int IMPORTANT_FOR_ACCESSIBILITY_AUTO = 0, IMPORTANT_FOR_ACCESSIBILITY_NO = 2;
    private int paddingStart, paddingTop, paddingEnd, paddingBottom, accessibility;
    public void setPadding(int left, int top, int right, int bottom) { setPaddingRelative(left, top, right, bottom); }
    public void setPaddingRelative(int start, int top, int end, int bottom) {
        paddingStart = start;
        paddingTop = top;
        paddingEnd = end;
        paddingBottom = bottom;
    }
    public int getPaddingStart() { return paddingStart; }
    public int getPaddingEnd() { return paddingEnd; }
    public void setImportantForAccessibility(int value) { accessibility = value; }
    public int getImportantForAccessibility() { return accessibility; }
    public void onInitializeAccessibilityNodeInfo(AccessibilityNodeInfo info) {}
    public void setBackground(Drawable value) { background = value; }
    public Drawable getBackground() { return background; }
    public void setBackgroundColor(int color) { backgroundColor = color; }
    public int getBackgroundColor() { return backgroundColor; }
    public void setAccessibilityLiveRegion(int value) {}
    public CharSequence getAccessibilityClassName() { return "android.view.View"; }
    public boolean hasFocus() { return false; }
    public void clearFocus() {}
    public boolean dispatchTouchEvent(MotionEvent event) { return false; }
    public android.os.IBinder getWindowToken() { return null; }
    public void setOnClickListener(OnClickListener value) { click = value; if (value != null) clickable = true; }
    public void setOnLongClickListener(OnLongClickListener value) { longClick = value; longClickable = value != null; }
    public void setLongClickable(boolean value) { longClickable = value; }
    public boolean performClick() { if (!enabled || !clickable || click == null) return false; click.onClick(this); return true; }
    public boolean performLongClick() { return enabled && longClickable && longClick != null && longClick.onLongClick(this); }
    public void setContentDescription(CharSequence value) { description = value; }
    public CharSequence getContentDescription() { return description; }
    public void setVisibility(int value) { visibility = value; }
    public int getVisibility() { return visibility; }
    public void setEnabled(boolean value) { enabled = value; }
    public boolean isEnabled() { return enabled; }
    public void setClickable(boolean value) { clickable = value; }
    public boolean isClickable() { return clickable; }
    public void setFocusable(boolean value) { focusable = value; }
    public boolean isFocusable() { return focusable; }
    public int getTop() { return top; }
    public void setTop(int value) { top = value; }
    public int getHeight() { return height; }
    public int getBottom() { return top + height; }
    public void setMeasuredHeightForTest(int value) { height = value; }
    public void setClipToOutline(boolean value) {}
    public void setSaveEnabled(boolean value) { saveEnabled = value; }
    public boolean isSaveEnabled() { return saveEnabled; }
    public void setImportantForAutofill(int value) { autofill = value; }
    public int getImportantForAutofill() { return autofill; }
}
