package android.view;

import java.util.ArrayList;
import java.util.List;

/** Host double: a test says when a layout has happened. */
public class ViewTreeObserver {
    public interface OnGlobalLayoutListener { void onGlobalLayout(); }
    public interface OnPreDrawListener { boolean onPreDraw(); }
    private final List<OnPreDrawListener> draws = new ArrayList<OnPreDrawListener>();
    public void addOnPreDrawListener(OnPreDrawListener value) { draws.add(value); }
    public void removeOnPreDrawListener(OnPreDrawListener value) { draws.remove(value); }
    public int preDrawListenersForTest() { return draws.size(); }
    public void preDrawForTest() {
        for (OnPreDrawListener listener : new ArrayList<OnPreDrawListener>(draws)) listener.onPreDraw();
    }

    private final List<OnGlobalLayoutListener> layouts = new ArrayList<OnGlobalLayoutListener>();
    public void addOnGlobalLayoutListener(OnGlobalLayoutListener value) { layouts.add(value); }
    public void removeOnGlobalLayoutListener(OnGlobalLayoutListener value) { layouts.remove(value); }
    public void dispatchForTest() {
        for (OnGlobalLayoutListener listener : new ArrayList<OnGlobalLayoutListener>(layouts)) listener.onGlobalLayout();
    }
    public interface OnWindowFocusChangeListener { void onWindowFocusChanged(boolean hasFocus); }
    private final List<OnWindowFocusChangeListener> focuses = new ArrayList<OnWindowFocusChangeListener>();
    /** Whether a window over this one has taken its focus. */
    public boolean coveredForTest;
    public void addOnWindowFocusChangeListener(OnWindowFocusChangeListener value) { focuses.add(value); }
    public void removeOnWindowFocusChangeListener(OnWindowFocusChangeListener value) { focuses.remove(value); }
    public int focusListenersForTest() { return focuses.size(); }
    public void focusForTest(boolean focused) {
        coveredForTest = !focused;
        for (OnWindowFocusChangeListener listener : new ArrayList<OnWindowFocusChangeListener>(focuses))
            listener.onWindowFocusChanged(focused);
    }
    public int listenersForTest() { return layouts.size(); }
}
