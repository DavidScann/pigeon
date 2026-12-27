package org.messengpui.nativeapp;

import android.os.ParcelFileDescriptor;
import java.io.IOException;

/** The native side of {@link MediaTransfer} and of sending from disk: see transfers.rs. */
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

    /**
     * Hands one file on disk to the session once, which keeps its own hold on it. 0 means it was refused and
     * nothing was queued.
     */
    static long send(long session, int route, String thread, NativeSendFlow.File file, MediaFiles files,
            boolean forwarded) {
        try (ParcelFileDescriptor copy = ParcelFileDescriptor.dup(file.large.descriptor())) {
            // Taken over and closed by the native side, whatever it answers.
            return sendNative(session, route, thread, file.name, file.mime, file.voiceNote, copy.detachFd(),
                    file.large.length(), files.directory.getAbsolutePath(), file.width, file.height,
                    file.thumbnail, file.caption, file.once, forwarded, file.reply, file.set);
        } catch (IOException gone) { return 0; }
    }

    static long[] uploadProgress(long session, long request) { return uploadProgressNative(session, request); }

    static boolean cancelUpload(long session, long request) { return cancelUploadNative(session, request); }

    private static native long sendNative(long session, int route, String thread, String name, String mime,
            boolean voiceNote, int descriptor, long length, String directory, int width, int height,
            byte[] thumbnail, String caption, boolean viewOnce, boolean forwarded,
            String reply, String set);
    /**
     * A piece of a video, of {@link MediaPieces#VIDEO} bytes, as {@link MediaPieces.Source} has it. Null too when
     * it can only be had whole. Blocks.
     */
    static native byte[] videoPieceNative(long session, String thread, String message, long token, int index);
    /** The bytes of a view-once photo or video, in memory only, or null. Uses nothing up; blocks. */
    static native byte[] viewOnceNative(long session, String thread, String message);
    /** Whether it may be shown now. True uses up one opening and tells the sender. */
    static native boolean openViewOnceNative(long session, String thread, String message);
    /** Nothing more of these pictures is on its way: what is uploaded of them goes as one message, or none does. */
    static native void settleSetNative(long session, String set, boolean send);
    private static native long[] uploadProgressNative(long session, long request);
    private static native boolean cancelUploadNative(long session, long request);
    private static native long beginNative();
    private static native long[] progressNative(long transfer);
    private static native void cancelNative(long transfer);
    private static native int endNative(long transfer);
    private static native Object openNative(long session, String thread, String message, long token,
            String directory, long room, long transfer);
}
