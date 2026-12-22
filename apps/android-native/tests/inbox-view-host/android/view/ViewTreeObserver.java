package android.view;

import java.util.ArrayList;
import java.util.List;

/** Host double: a test says when a layout has happened. */
public class ViewTreeObserver {
    public interface OnGlobalLayoutListener { void onGlobalLayout(); }

    private final List<OnGlobalLayoutListener> layouts = new ArrayList<OnGlobalLayoutListener>();
    public void addOnGlobalLayoutListener(OnGlobalLayoutListener value) { layouts.add(value); }
    public void removeOnGlobalLayoutListener(OnGlobalLayoutListener value) { layouts.remove(value); }
    public void dispatchForTest() {
        for (OnGlobalLayoutListener listener : new ArrayList<OnGlobalLayoutListener>(layouts)) listener.onGlobalLayout();
    }
    public int listenersForTest() { return layouts.size(); }
}
