package org.messengpui.nativeapp;

/** The native side of {@link MediaTransfer}: see transfers.rs. */
final class NativeMedia implements MediaTransfer.Calls {
    static { System.loadLibrary("messenger_android"); }

    static final MediaTransfer.Calls SESSION = new NativeMedia();

    private NativeMedia() {}

    @Override public long begin() { return beginNative(); }
    @Override public long[] progress(long transfer) { return progressNative(transfer); }
    @Override public void cancel(long transfer) { cancelNative(transfer); }
    @Override public int end(long transfer) { return endNative(transfer); }

    @Override public Object open(long session, String thread, String message, long token, String directory,
            long room, long transfer) {
        return openNative(session, thread, message, token, directory, room, transfer);
    }

    private static native long beginNative();
    private static native long[] progressNative(long transfer);
    private static native void cancelNative(long transfer);
    private static native int endNative(long transfer);
    private static native Object openNative(long session, String thread, String message, long token,
            String directory, long room, long transfer);
}
