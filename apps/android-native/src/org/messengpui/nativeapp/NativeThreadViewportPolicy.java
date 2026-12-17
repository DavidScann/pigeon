package org.messengpui.nativeapp;

/** Computes non-accumulating system-bar and IME padding for the local thread screen. */
final class NativeThreadViewportPolicy {
    private NativeThreadViewportPolicy() {}

    static int safeInset(int basePadding, int currentInset, int stableInset) {
        return Math.max(Math.max(0, basePadding), Math.max(Math.max(0, currentInset), Math.max(0, stableInset)));
    }

    static int bottomInset(int basePadding, int currentInset, int stableInset, int imeInset) {
        return Math.max(safeInset(basePadding, currentInset, stableInset), Math.max(0, imeInset));
    }
}
