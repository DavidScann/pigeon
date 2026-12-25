package org.messengpui.nativeapp;

/** Notes and stories. Each is one request or one download and waits for it: call them on a worker. */
final class NativeStories {
    static { System.loadLibrary("messenger_android"); }

    private NativeStories() {}

    /** Lines of ID, name, whether something is up and whether it was seen. Null when it could not be read. */
    static native String[] trayNative(long handle);
    /** The cards of up to five people of the tray, their IDs with commas between. Marks nothing as seen. */
    static native String[] cardsNative(long handle, String people);
    /** The photo or video of a listed story, or the still of a video. */
    static native byte[] fileNative(long handle, String story, boolean still);
    static native byte[] faceNative(long handle, String person);
    /** Tells the owner that this one was opened. False when nothing was told, as with receipts off. */
    static native boolean seenNative(long handle, String story);
}
