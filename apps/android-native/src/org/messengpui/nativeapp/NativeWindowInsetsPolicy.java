package org.messengpui.nativeapp;

/** Stable horizontal/navigation insets plus IME occlusion for scrollable native forms. */
final class NativeWindowInsetsPolicy {
    private NativeWindowInsetsPolicy() {}

    static int safeInset(int basePadding, int currentInset, int stableInset) {
        return Math.max(0, Math.max(basePadding, Math.max(currentInset, stableInset)));
    }
}
