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

    /**
     * Starts the single background session; 0 means the stored record was rejected. {@code e2eeKey} is
     * the 32-byte data key for the encrypted-chat device state, or null to leave that client off. Rust
     * copies it; the caller zeroes its own array afterwards.
     */
    static native long startNative(byte[] storedRecord, String inboxPath, boolean allowSend, byte[] e2eeKey);

    /**
     * Asks the encrypted-chat client to register this device. True only for the first request made while
     * the status phase is {@code not_registered}. Call it from the explicit button and nowhere else.
     */
    static native boolean registerE2eeNative(long handle);

    static native String statusNative(long handle);

    /** Queues one text for a thread; 0 means refused (read-only session, invalid input or full queue). */
    static native long sendTextNative(long handle, long threadKey, String text);

    /**
     * Explicit sign-out of the encrypted-chat device. Removes it from the Messenger account when it is
     * registered and connected, stops the client and erases its local state. Blocks for up to about
     * {@code timeoutMs} plus a few seconds, so call it off the main thread. Result: 0 nothing to remove,
     * 1 removed, 2 not connected, 3 refused, 4 no answer; add 16 when the local state could not be erased.
     * See {@link NativeE2eeText#removal}. A failure here must never block the caller's own sign-out.
     */
    static native int signOutE2eeNative(long handle, long timeoutMs);

    static native void stopNative(long handle);
}
