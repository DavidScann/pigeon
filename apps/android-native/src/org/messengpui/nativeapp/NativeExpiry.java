package org.messengpui.nativeapp;

/** Disappearing messages in the saved inbox. No call here touches the network. */
final class NativeExpiry {
    static { System.loadLibrary("messenger_android"); }

    private NativeExpiry() {}

    /** Removes what is due and erases its files. See {@link ExpiryRules} for the answer. Worker only. */
    static native long sweepNative(long handle, String inbox, String account);

    /** The chat's setting, or -1 when it is off or unknown. Worker only. */
    static native long settingNative(String inbox, String account, String thread);

    /** The chat was seen up to {@code head}. True when a "seen once" clock started. Worker only. */
    static native boolean seenNative(String inbox, String account, String thread, String head);
}
