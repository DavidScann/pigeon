package org.messengpui.nativeapp;

/** The rows of a chat, worked out in Rust for every app of Pigeon ({@code messenger-app}). Reads nothing. */
final class NativeRows {
    static { System.loadLibrary("messenger_android"); }

    private NativeRows() {}

    /**
     * Which messages share a row. Each has one place in every array, the oldest first.
     *
     * @param senders of a photo or a video that may stand with others, or null for any other message
     * @param sets    the name of its set, or null
     * @param places  its place in that
     * @param starts  the one that begins a row of its own, or -1
     * @return of each row how many it has, then those in the order they were picked
     */
    static native int[] togetherNative(String[] senders, String[] sets, int[] places, long[] times, int starts);
}
