package org.messengpui.nativeapp;

/** Native Rust owns all chat mutations and snapshot validation. No pointers cross JNI. */
public final class NativeCore {
    static { System.loadLibrary("messenger_android"); }
    private NativeCore() { }
    public static native String dispatch(String snapshot, String action);

    /** Blocking login transport: call only on the login worker. Result contains no session authority. */
    public static native String authLogin(String identifier, String password, String configurationPath);
    // V2 native status/handle only. Candidate content is consumed by the private backend.
    static native long[] authPrepareLogin(String identifier, String password, String configurationPath, String userAgent);
    static native String authCandidateAccount(long handle);
    static native byte[] authTakeCandidate(long handle);
    static native boolean authDiscardCandidate(long handle);
    static native boolean authValidateCandidate(String account, byte[] candidate);

    /** Opaque process-local session; its contents remain owned by Rust. */
    public static native String openSession(String snapshot);
    public static native String searchSession(long handle, long generation, String query);
    public static native String prepareDraft(long handle, long generation, long threadId, String text);
    public static native boolean commitDraft(long handle, long transaction, long generation);
    public static native boolean abortDraft(long handle, long transaction, long generation);
    public static native boolean closeSession(long handle);
    /** Destructive process-local cleanup only after durable state cannot be reconciled. */
    public static native boolean discardSession(long handle);
}
