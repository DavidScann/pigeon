package org.messengpui.nativeapp;

import java.util.Arrays;

/** The server search entry points with no session behind the handle: nothing is queued and nothing breaks. */
public final class NativeSearchTest {
    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }

    public static void main(String[] args) {
        String[] failed = {"failed", "0"};
        for (long handle : new long[] {0, -1, 424242}) {
            check(NativeSearch.searchNative(handle, "42", "synthetic") == 0, "no session, no search");
            check(NativeSearch.searchNative(handle, null, null) == 0, "null text");
            check(Arrays.equals(failed, NativeSearch.resultNative(handle, 1)), "an unknown search failed");
            check(!NativeSearch.moreNative(handle, 1), "no next page");
            NativeSearch.closeNative(handle, 1);
        }
        System.out.println("NativeSearchTest passed");
    }
}
