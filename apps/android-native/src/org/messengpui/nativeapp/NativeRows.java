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

    /** Flags of {@link #storiesNative}. */
    static final int OWN = 1, SHOWN = 2, UNSEEN = 4, NOTE = 8, ANSWERED = 16;

    /**
     * Who stands in the row of notes and stories, in Messenger's order. The people have one place in every array.
     *
     * @param ids     of the people, as the server lists them, the closest first
     * @param threads the chats with them, or null
     * @param minutes since when each is active, or -1
     * @param notes   when each one's note came, in Unix seconds
     * @param chats   the one-to-one chats whose person is active, and since when
     * @return a person's place, or -1 less that of a chat
     */
    static native int[] storiesNative(String[] ids, String[] threads, int[] flags, int[] minutes, long[] notes,
            String[] chats, int[] since, long now);
}
