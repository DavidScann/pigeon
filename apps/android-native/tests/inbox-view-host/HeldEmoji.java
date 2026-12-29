package org.messengpui.nativeapp;

import android.view.ViewGroup;
import android.widget.TextView;

/** Stands in for the drawn emoji. */
final class HeldEmoji {
    void begin(TextView button, ViewGroup rows) {}
    void grow(long millis) {}
    void leaving(boolean on) {}
    void sent(int size) {}
    void landed() {}
    void drop() {}
    void pop() {}
}
