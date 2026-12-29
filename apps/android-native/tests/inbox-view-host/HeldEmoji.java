package org.messengpui.nativeapp;

import android.widget.TextView;

/** Stands in for the drawn emoji: keeps what it was told to show. */
final class HeldEmoji {
    int size;
    boolean leaving;

    void grow(TextView from, int size) { this.size = size; }
    void leaving(boolean on) { leaving = on; }
    void end(boolean back) { size = 0; }
}
