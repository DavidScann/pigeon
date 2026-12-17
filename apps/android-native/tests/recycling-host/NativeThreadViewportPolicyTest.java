package org.messengpui.nativeapp;

/** Pure host checks for stable and keyboard inset selection without a device. */
public final class NativeThreadViewportPolicyTest {
    private static void check(int expected, int actual, String name) {
        if (expected != actual) throw new AssertionError(name + ": expected " + expected + ", got " + actual);
    }

    public static void main(String[] args) {
        check(0, NativeThreadViewportPolicy.safeInset(0, 0, 0), "zero insets");
        check(12, NativeThreadViewportPolicy.safeInset(12, 0, 0), "base padding retained");
        check(24, NativeThreadViewportPolicy.safeInset(8, 24, 16), "current system inset wins");
        check(30, NativeThreadViewportPolicy.safeInset(8, 12, 30), "stable inset wins");
        check(0, NativeThreadViewportPolicy.safeInset(-1, -2, -3), "negative inputs ignored");
        check(24, NativeThreadViewportPolicy.bottomInset(8, 24, 16, 0), "navigation inset with keyboard hidden");
        check(260, NativeThreadViewportPolicy.bottomInset(8, 24, 16, 260), "IME inset raises composer above keyboard");
        check(30, NativeThreadViewportPolicy.bottomInset(8, 12, 30, 20), "navigation inset remains when IME is smaller");
        check(0, NativeThreadViewportPolicy.bottomInset(-1, -2, -3, -4), "negative bottom insets ignored");
        System.out.println("PASS thread viewport stable/system/IME inset policy");
    }
}
