package android.view;

import android.content.Context;
import android.graphics.drawable.Drawable;
import android.view.accessibility.AccessibilityNodeInfo;

public class View implements Drawable.Callback {
    private int scrollY;
    public int getScrollY() { return scrollY; }
    public static final int LAYOUT_DIRECTION_RTL = 1;
    public static final int TEXT_ALIGNMENT_GRAVITY = 1, TEXT_ALIGNMENT_VIEW_START = 5, TEXT_ALIGNMENT_VIEW_END = 6;
    public static final int IMPORTANT_FOR_ACCESSIBILITY_YES = 1, IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS = 4;
    private float translationX;
    private int direction;
    public void setLayoutDirection(int direction) { this.direction = direction; }
    public int getLayoutDirection() { return direction; }
    public void setTranslationX(float x) { translationX = x; }
    public float getTranslationX() { return translationX; }
    private float alpha = 1;
    public void setAlpha(float value) { alpha = value; }
    public float getAlpha() { return alpha; }
    private float translationY;
    public void setTranslationY(float y) { translationY = y; }
    public float getTranslationY() { return translationY; }
    public interface OnFocusChangeListener { void onFocusChange(View view, boolean focused); }
    private OnFocusChangeListener focusChange;
    public void setOnFocusChangeListener(OnFocusChangeListener value) { focusChange = value; }
    public void focusForTest(boolean focused) { if (focusChange != null) focusChange.onFocusChange(this, focused); }
    private int left, right = 240;
    private ViewParent parent;
    public ViewParent getParent() { return parent; }
    /** Set by the groups of this double. */
    void attachTo(ViewParent value) {
        if (parent == value) return;
        parent = value;
        if (value != null) onAttachedToWindow();
        else onDetachedFromWindow();
    }
    protected void onAttachedToWindow() {}
    protected void onDetachedFromWindow() {}
    protected void onWindowVisibilityChanged(int visibility) {}
    public void windowVisibilityForTest(int visibility) { onWindowVisibilityChanged(visibility); }
    public boolean drawForTest() {
        android.graphics.Canvas canvas = new android.graphics.Canvas();
        onDraw(canvas);
        return !canvas.drawn.toString().isEmpty();
    }
    public int getLeft() { return left; }
    public int getRight() { return right; }
    public int getWidth() { return right - left; }
    public static final int VISIBLE = 0;
    public static final int INVISIBLE = 4;
    public static final int GONE = 8;
    public static final int IMPORTANT_FOR_AUTOFILL_NO = 2;
    public static final int ACCESSIBILITY_LIVE_REGION_NONE = 0, ACCESSIBILITY_LIVE_REGION_POLITE = 1;

    public interface OnLayoutChangeListener {
        void onLayoutChange(View v, int l, int t, int r, int b, int oldL, int oldT, int oldR, int oldB);
    }
    private final java.util.List<OnLayoutChangeListener> layouts = new java.util.ArrayList<>();
    public void addOnLayoutChangeListener(OnLayoutChangeListener value) { if (!layouts.contains(value)) layouts.add(value); }
    public void removeOnLayoutChangeListener(OnLayoutChangeListener value) { layouts.remove(value); }
    public interface OnClickListener { void onClick(View view); }
    public interface OnTouchListener { boolean onTouch(View view, MotionEvent event); }
    private OnTouchListener touch;
    private boolean pressed;
    public void setOnTouchListener(OnTouchListener value) { touch = value; }
    public void setPressed(boolean value) { pressed = value; }
    public boolean isPressed() { return pressed; }
    public boolean performHapticFeedback(int kind) { return true; }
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
    public void setMinimumWidth(int value) {}
    public int getMinimumHeight() { return minimumHeight; }
    public void setStateListAnimator(android.animation.StateListAnimator value) {}

    /** The same packing of a size and a mode as Android's. */
    public static class MeasureSpec {
        public static final int UNSPECIFIED = 0, EXACTLY = 1 << 30, AT_MOST = 2 << 30;
        public static int makeMeasureSpec(int size, int mode) { return size | mode; }
        public static int getSize(int spec) { return spec & 0x3fffffff; }
        public static int getMode(int spec) { return spec & 0xc0000000; }
    }
    protected void onMeasure(int width, int height) {
        measuredWidthSpec = width;
        // An unmeasured double stands as tall as its minimum, or a line of text.
        setMeasuredDimension(MeasureSpec.getMode(width) == MeasureSpec.EXACTLY ? MeasureSpec.getSize(width)
                : Math.min(MeasureSpec.getSize(width), intrinsicWidthForTest()),
                MeasureSpec.getMode(height) == MeasureSpec.EXACTLY ? MeasureSpec.getSize(height)
                : Math.min(MeasureSpec.getSize(height), intrinsicHeightForTest()));
    }
    private int measuredWidth, measuredHeight;
    protected int intrinsicWidthForTest() { return 40; }
    protected int intrinsicHeightForTest() { return Math.max(48, minimumHeight); }
    protected final void setMeasuredDimension(int width, int height) { measuredWidth = width; measuredHeight = height; }
    public final void measure(int width, int height) { onMeasure(width, height); }
    public int getMeasuredWidth() { return measuredWidth; }
    public int getMeasuredHeight() { return measuredHeight; }
    public void layout(int l, int t, int r, int b) {
        int oldWidth = right - left, oldHeight = height;
        boolean changed = l != left || t != top || r != right || b - t != height;
        left = l;
        top = t;
        right = r;
        height = b - t;
        if (laidOut) {
            if (oldWidth != r - l || oldHeight != b - t) onSizeChanged(r - l, b - t, oldWidth, oldHeight);
        } else onSizeChanged(r - l, b - t, 0, 0);
        laidOut = true;
        onLayout(changed, l, t, r, b);
    }
    private boolean laidOut;
    protected void onSizeChanged(int w, int h, int oldWidth, int oldHeight) {}
    protected void onLayout(boolean changed, int l, int t, int r, int b) {}
    private int layoutRequests;
    public void requestLayout() { layoutRequests++; }
    public int layoutRequestsForTest() { return layoutRequests; }
    public void invalidate() {}
    public boolean isAttachedToWindow() { return false; }
    public void postInvalidateDelayed(long delay) {}
    public void invalidateOutline() {}
    public void draw(android.graphics.Canvas canvas) { onDraw(canvas); }
    protected void onDraw(android.graphics.Canvas canvas) {}
    public void getLocationInWindow(int[] out) {
        int x = 0, y = 0;
        for (Object view = this; view instanceof View; view = ((View) view).parent) {
            x += ((View) view).getLeft();
            y += ((View) view).getTop();
        }
        out[0] = x;
        out[1] = y;
    }
    public boolean hasWindowFocus() { return !getViewTreeObserver().coveredForTest; }
    public android.view.ViewTreeObserver getViewTreeObserver() {
        Object view = this;
        while (view instanceof View && ((View) view).parent != null) view = ((View) view).parent;
        View top = (View) view;
        if (top.observer == null) top.observer = new ViewTreeObserver();
        return top.observer;
    }
    private ViewTreeObserver observer;
    public boolean onTouchEvent(MotionEvent event) { return false; }
    public boolean post(Runnable task) { posted.add(task); return true; }
    /** Posted work of every view, in order, run by a test. */
    public static final java.util.ArrayDeque<Runnable> posted = new java.util.ArrayDeque<>();
    public static void runPostedForTest() {
        while (!posted.isEmpty()) posted.remove().run();
    }
    public boolean requestFocus() { return true; }
    public void setFocusableInTouchMode(boolean value) {}
    public void setElevation(float value) {}
    public void setAccessibilityPaneTitle(CharSequence value) {}
    private final java.util.List<Integer> performed = new java.util.ArrayList<>();
    public boolean performAccessibilityAction(int action, android.os.Bundle arguments) {
        performed.add(action);
        return true;
    }
    public java.util.List<Integer> performedForTest() { return performed; }
    private boolean clipToOutline;
    public boolean getClipToOutline() { return clipToOutline; }
    /** Runs a measure pass and reports the height the view's own class settled on. */
    public int heightForTest() {
        measure(MeasureSpec.makeMeasureSpec(411, MeasureSpec.EXACTLY), MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED));
        return getMeasuredHeight();
    }
    /** Runs a measure pass and reports the width the view's own class was given. */
    public int measureForTest(int width, int height) {
        onMeasure(width, height);
        return measuredWidthSpec;
    }

    private Runnable later;
    public void setPivotX(float x) {}
    public void setPivotY(float y) {}
    public void setScaleX(float scale) {}
    private float rotation;
    public void setRotation(float degrees) { rotation = degrees; }
    public float getRotation() { return rotation; }
    public void setScaleY(float scale) {}
    public void postOnAnimation(Runnable action) { post(action); }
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
    public void setSelected(boolean value) { selected = value; }
    public boolean isSelected() { return selected; }

    public void setTag(Object value) { tag = value; }
    public Object getTag() { return tag; }
    public void setLayoutParams(ViewGroup.LayoutParams value) { layout = value; }
    public ViewGroup.LayoutParams getLayoutParams() { return layout; }
    public static final int IMPORTANT_FOR_ACCESSIBILITY_AUTO = 0, IMPORTANT_FOR_ACCESSIBILITY_NO = 2;
    private int paddingStart, paddingTop, paddingEnd, paddingBottom, accessibility;
    public void setPadding(int left, int top, int right, int bottom) { setPaddingRelative(left, top, right, bottom); }
    public int getPaddingLeft() { return paddingStart; }
    public int getPaddingTop() { return paddingTop; }
    public int getPaddingRight() { return paddingEnd; }
    public int getPaddingBottom() { return paddingBottom; }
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
    public void setBackground(Drawable value) {
        background = value;
        if (value != null) value.setCallback(this);
    }
    private Drawable foreground;
    public void setForeground(Drawable value) { foreground = value; }
    public Drawable getForeground() { return foreground; }
    private int textAlignment = 1;
    public void setTextAlignment(int value) { textAlignment = value; }
    public static final int TEXT_DIRECTION_LTR = 3;
    public void setTextDirection(int value) {}
    public int getTextAlignment() { return textAlignment; }
    public Drawable getBackground() { return background; }
    public void setBackgroundColor(int color) { backgroundColor = color; }
    public int getBackgroundColor() { return backgroundColor; }
    private int liveRegion;
    public void setAccessibilityLiveRegion(int value) { liveRegion = value; }
    public int getAccessibilityLiveRegion() { return liveRegion; }
    /** What was spoken through any view, in order. */
    public static final java.util.List<String> announced = new java.util.ArrayList<>();
    public void announceForAccessibility(CharSequence text) { announced.add(text.toString()); }
    public void setAccessibilityHeading(boolean value) {}
    public void setBackgroundResource(int resource) {}
    public void setOutlineProvider(ViewOutlineProvider value) {}
    public CharSequence getAccessibilityClassName() { return "android.view.View"; }
    public boolean hasFocus() { return false; }
    public void clearFocus() {}
    public boolean dispatchTouchEvent(MotionEvent event) { return touch != null && touch.onTouch(this, event); }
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
    public boolean isLongClickable() { return longClickable; }
    public void setFocusable(boolean value) { focusable = value; }
    public boolean isFocusable() { return focusable; }
    public int getTop() { return top; }
    public void setTop(int value) { top = value; }
    public int getHeight() { return height; }
    public int getBottom() { return top + height; }
    public void setMeasuredHeightForTest(int value) { height = value; }
    public void setClipToOutline(boolean value) { clipToOutline = value; }
    public void setSaveEnabled(boolean value) { saveEnabled = value; }
    public boolean isSaveEnabled() { return saveEnabled; }
    public void setImportantForAutofill(int value) { autofill = value; }
    public int getImportantForAutofill() { return autofill; }
}
