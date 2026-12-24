package org.messengpui.nativeapp;

/** Public identity keys from the saved encrypted device state. No call here writes or touches the network. */
final class NativeCompareKeys {
    static { System.loadLibrary("messenger_android"); }

    private NativeCompareKeys() {}

    /**
     * This device's key (empty when it has none), then member, device and key for every saved identity of
     * {@code members}. Null when the state cannot be read. Worker only.
     */
    static native String[] keysNative(String directory, String account, byte[] e2eeKey, String[] members);
}
