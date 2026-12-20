package org.messengpui.nativeapp;

/**
 * JNI boundary that names the other person of a one-to-one conversation, so a call can be handed to
 * Meta's Messenger. It reads the saved inbox; it never writes, never places a call and never touches
 * the network. The reply holds an account id and a name, so callers use them at once and keep neither.
 */
final class NativeCalls {
    static { System.loadLibrary("messenger_android"); }

    private NativeCalls() {}

    /**
     * JSON {@code {"ok":true,"peer":"<id>"|null,"encrypted":bool,"title":"<name>"|null}} or
     * {@code {"ok":false,"error":"<code>"}}. {@code peer} is null for a group or an unknown thread.
     */
    static native String targetNative(String inboxPath, String account, String threadId);
}
