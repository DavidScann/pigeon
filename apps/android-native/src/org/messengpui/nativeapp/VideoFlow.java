package org.messengpui.nativeapp;

import android.content.Context;
import android.net.Uri;
import android.os.Build;
import android.os.Debug;
import android.os.ParcelFileDescriptor;
import android.os.Process;
import android.util.Log;
import java.io.IOException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;

/**
 * The videos of one screen: opening a picked one, converting it and saying how that went. Conversions queue on a
 * worker of their own, so that they keep nothing else waiting; {@link VideoMaker} holds them to one at a time in
 * the process. Logs say sizes and times, never names.
 */
final class VideoFlow {
    private static final String TAG = "VideoMake";

    private final Context context;
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final VideoMaker maker = new VideoMaker(() -> Process.setThreadPriority(Process.THREAD_PRIORITY_DEFAULT));

    VideoFlow(Context context) { this.context = context; }

    /** Whether this Android can be asked to bring high dynamic range to normal colour. */
    static boolean toneMaps() { return Build.VERSION.SDK_INT >= 31; }

    /** False when the screen is closing and {@code work} will not run. */
    boolean execute(Runnable work) {
        try { worker.execute(work); }
        catch (RejectedExecutionException closing) { return false; }
        return true;
    }

    /** What is queued still runs, and finds its watch cancelled. */
    void shutdown() { worker.shutdown(); }

    private MediaFiles files() { return MediaFiles.in(context.getNoBackupFilesDir()); }

    /** Off the main thread. {@code stated}, or for a video whose provider states no size, the open file's. */
    long size(Uri uri, String mime, String name, long stated) {
        if (stated >= 0 || !VideoRules.isVideo(mime, name)) return stated;
        try (ParcelFileDescriptor open = context.getContentResolver().openFileDescriptor(uri, "r")) {
            return open == null ? -1 : open.getStatSize();
        } catch (IOException | RuntimeException unknown) { return -1; }
    }

    /** Off the main thread. Whether this file, for a chat of this kind, is converted. */
    boolean wants(Uri uri, MediaForms.Described file, boolean encrypted, boolean asVideo) {
        return VideoRules.wants(file.mime, file.title, size(uri, file.mime, file.title, file.size),
                LargeAttachment.limit(encrypted), asVideo);
    }

    /** Off the main thread. */
    VideoInput open(Uri uri, long stated, LargeAttachment.Watch watch) throws IOException {
        return VideoInput.open(context.getContentResolver(), uri, stated, files(), watch);
    }

    /** Off the main thread. The source where it lies, or null when {@link #open} has to be asked. */
    VideoInput inPlace(Uri uri) {
        try { return VideoInput.inPlace(context.getContentResolver(), uri); }
        catch (IOException | RuntimeException unopened) { return null; }
    }

    /** Off the main thread. What the video is, or words why it cannot be read. */
    VideoRules.Facts facts(VideoInput input, LargeAttachment.Watch watch) throws IOException {
        try {
            return maker.facts(new AndroidVideo(input), watch::cancelled);
        } catch (LargeAttachment.Cancelled given) {
            throw given;
        } catch (VideoRules.Refused stuck) {
            // A file Android cannot parse comes out as a failed conversion; say what it is.
            throw VideoRules.FAILED.equals(stuck.getMessage()) ? new VideoRules.Refused(VideoRules.UNREADABLE) : stuck;
        }
    }

    /**
     * Off the main thread, for as long as it takes.
     *
     * @param sealed leaves room for the copy that sealing makes
     */
    VideoMaker.Result convert(VideoInput input, long limit, boolean sealed, LargeAttachment.Watch watch)
            throws IOException {
        long began = System.nanoTime();
        Log.i(TAG, "start source=" + input.length() + " limit=" + limit);
        long[] heap = new long[1];
        watch.percent = 0;
        try {
            VideoMaker.Result made = maker.make(new AndroidVideo(input), limit, sealed, toneMaps(), files(),
                    new VideoMaker.Watch() {
                        @Override public boolean cancelled() {
                            return watch.cancelled() || MessengerSyncState.signingOut;
                        }
                        @Override public void at(int percent) {
                            watch.percent = percent;
                            Runtime runtime = Runtime.getRuntime();
                            heap[0] = Math.max(heap[0], runtime.totalMemory() - runtime.freeMemory()
                                    + Debug.getNativeHeapAllocatedSize());
                        }
                    });
            Log.i(TAG, "end made=" + made.data.length() + " peak=" + made.peak + " size=" + made.width + "x"
                    + made.height + (made.repacked ? " moved" : " encoded") + " heap=" + heap[0] + " ms="
                    + (System.nanoTime() - began) / 1_000_000);
            return made;
        } catch (IOException failed) {
            Log.i(TAG, "end " + failed.getClass().getSimpleName() + " heap=" + heap[0] + " ms="
                    + (System.nanoTime() - began) / 1_000_000);
            throw failed;
        }
    }

    /** Why a video was not made, in words for the person, or null for giving up. */
    static String refusal(Throwable failure, long limit) {
        return failure instanceof VideoRules.Refused ? failure.getMessage() : LargePick.refusal(failure, limit);
    }
}
