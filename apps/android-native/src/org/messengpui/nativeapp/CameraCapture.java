package org.messengpui.nativeapp;

import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.provider.MediaStore;

/**
 * Camera capture for a supported chat. The capture intent writes into one app-private cache
 * file exposed through {@link CaptureProvider}. What is read from it goes through {@link MediaCleaner} like any
 * other file. The pure rules — mime and file names — are static members for host tests.
 *
 * <p>Implementation choice: photos are JPEG and videos MP4, the two formats every camera app writes
 * and the upload path accepts.
 */
final class CameraCapture {
    static String mimeFor(boolean video) { return video ? "video/mp4" : "image/jpeg"; }

    static String fileName(boolean video) { return video ? "capture.mp4" : "capture.jpg"; }

    /** The capture action for this kind. */
    static String action(boolean video) {
        return video ? MediaStore.ACTION_VIDEO_CAPTURE : MediaStore.ACTION_IMAGE_CAPTURE;
    }

    /** The capture intent writing {@code output}, with the write grant the camera app needs. */
    static Intent captureIntent(boolean video, Uri output, boolean encrypted) {
        Intent intent = new Intent(action(video));
        intent.putExtra(MediaStore.EXTRA_OUTPUT, output);
        intent.setClipData(android.content.ClipData.newRawUri("Camera output", output));
        // More than a chat takes, since a recording over its limit is made smaller afterwards.
        if (video) intent.putExtra(MediaStore.EXTRA_SIZE_LIMIT, VideoRules.CAPTURE_BYTES);
        intent.addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
        return intent;
    }

    /** True when some app can answer the capture action. False when no camera app is installed. */
    static boolean available(Context context, boolean video) {
        try {
            Intent probe = new Intent(action(video));
            return context.getPackageManager().resolveActivity(probe, 0) != null;
        } catch (RuntimeException failed) {
            return false;
        }
    }
}