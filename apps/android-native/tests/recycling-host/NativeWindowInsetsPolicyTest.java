package org.messengpui.nativeapp;

public final class NativeWindowInsetsPolicyTest {
    private NativeWindowInsetsPolicyTest() {}

    public static void main(String[] ignored) {
        expect(24, NativeWindowInsetsPolicy.safeInset(0, 12, 24), "stable cutout wins");
        expect(280, NativeWindowInsetsPolicy.safeInset(0, 280, 24), "IME occlusion wins");
        expect(24, NativeWindowInsetsPolicy.safeInset(0, 0, 24), "hidden IME returns to nav bar");
        expect(8, NativeWindowInsetsPolicy.safeInset(8, 0, 0), "preserve authored padding");
        expect(0, NativeWindowInsetsPolicy.safeInset(-3, -2, -1), "clamp invalid insets");
    }

    private static void expect(int expected, int actual, String behavior) {
        if (actual != expected) {
            throw new AssertionError(behavior + ": expected " + expected + ", got " + actual);
        }
    }
}
