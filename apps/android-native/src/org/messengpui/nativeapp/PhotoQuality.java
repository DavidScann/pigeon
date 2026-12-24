package org.messengpui.nativeapp;

import java.util.Arrays;

/** One photo confirmation. The higher-quality choice keeps the prepared file.
 * The standard edge is our choice until we can compare received dimensions. */
final class PhotoQuality {
    static final int EDGE = 2048;
    private final NativeSendFlow.File original;
    private NativeSendFlow.File smaller;
    private boolean hd = true, preparing, closed;

    PhotoQuality(NativeSendFlow.File original) { this.original = original; }

    static boolean offered(NativeSendFlow.File file) {
        return !file.sticker && !file.gif && file.large == null && file.width > 0 && file.height > 0
                && Math.max(file.width, file.height) > EDGE && Math.max(file.width, file.height) <= 32768
                && file.mime.equals(MediaCleaner.imageType(file.bytes)) && PhotoEdit.editable(file.mime, file.bytes);
    }

    /** Largest power-of-two decode sample that leaves enough detail, subject to the editor's bound. */
    static int sample(int width, int height) {
        int sample = PhotoEdit.sample(width, height, PhotoEdit.MAX_PIXELS);
        while (Math.max(width, height) / sample >= 2 * EDGE) sample *= 2;
        return sample;
    }

    /** Dimensions after turning upright. Never enlarge an already-small decode. */
    static int[] fit(int width, int height) {
        double scale = Math.min(1, (double) EDGE / Math.max(width, height));
        return new int[] {Math.max(1, (int) Math.round(width * scale)),
                Math.max(1, (int) Math.round(height * scale))};
    }

    /** Main thread. True once per conversion, even through quick changes of mind. */
    boolean choose(boolean high) {
        if (closed) return false;
        hd = high;
        if (high || preparing || smaller != null) return false;
        preparing = true;
        return true;
    }

    /** Takes the worker's result, including when the question is already gone. */
    void prepared(NativeSendFlow.File file) {
        if (closed || !preparing) { wipe(file); return; }
        preparing = false;
        smaller = file;
    }

    boolean busy() { return !closed && !hd && preparing; }
    NativeSendFlow.File selected() { return closed ? null : hd ? original : smaller; }

    /** The confirmation owns the original. We own only the smaller copy. */
    void close() {
        closed = true;
        wipe(smaller);
        smaller = null;
    }

    private static void wipe(NativeSendFlow.File file) {
        if (file == null) return;
        Arrays.fill(file.bytes, (byte) 0);
        Arrays.fill(file.thumbnail, (byte) 0);
    }
}
