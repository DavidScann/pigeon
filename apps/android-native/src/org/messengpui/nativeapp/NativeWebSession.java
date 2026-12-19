package org.messengpui.nativeapp;

/**
 * JNI boundary for the background Meta web-session connection.
 *
 * <p>Status strings are content-free JSON: phase, counts, error codes and send states.
 * Message text never crosses back into Java through this class.
 */
final class NativeWebSession {
    static { System.loadLibrary("messenger_android"); }

    private NativeWebSession() {}

    /** Starts the single background session; 0 means the stored record was rejected. */
    static native long startNative(byte[] storedRecord, String inboxPath, boolean allowSend);

    static native String statusNative(long handle);

    /** Queues one text for a thread; 0 means refused (read-only session, invalid input or full queue). */
    static native long sendTextNative(long handle, long threadKey, String text);

    static native void stopNative(long handle);
}
