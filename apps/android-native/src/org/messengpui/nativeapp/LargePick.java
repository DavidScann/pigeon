package org.messengpui.nativeapp;

import java.io.IOException;
import java.io.InputStream;
import java.util.function.BooleanSupplier;

/**
 * One picked file that is too large for memory, made ready: a picture is made smaller and then lives in memory,
 * anything else is held in a private file. No Android types, host-tested.
 */
final class LargePick {
    final String name, mime;
    /** The smaller picture, else null. */
    final byte[] picture;
    /** The private file it is sent from, else null. */
    final MediaData held;
    /** Whether nothing is left to warn about. */
    final boolean clean;
    /** How long the picked file was. */
    final long original;
    /** The size of the smaller picture, else 0. */
    final int width, height;

    private LargePick(String name, String mime, byte[] picture, MediaData held, boolean clean, long original,
            int width, int height) {
        this.name = name;
        this.mime = mime;
        this.picture = picture;
        this.held = held;
        this.clean = clean;
        this.original = original;
        this.width = width;
        this.height = height;
    }

    /**
     * Worker only. Copies {@code in} into a private file within {@code limit}. A picture is then made smaller
     * and the copy goes. {@code sealed} leaves room for the copy that sealing makes.
     *
     * @throws LargePicture.Moving for an animated picture
     * @throws LargePicture.Unreadable for a picture that cannot be made smaller, which is never sent as it is
     */
    static LargePick read(InputStream in, long expected, String title, String mime, MediaFiles files, long limit,
            boolean sealed, LargePicture.Codec codec, LargeAttachment.Watch watch) throws IOException {
        boolean picture = mime.startsWith("image/");
        LargeAttachment copy = LargeAttachment.copy(in, expected, files, limit, sealed && !picture, watch);
        if (!picture) return new LargePick(title, mime, null, copy.data, copy.clean, copy.data.length(), 0, 0);
        long original = copy.data.length();
        BooleanSupplier cancelled = watch == null ? () -> false : watch::cancelled;
        try {
            LargePicture.Made made = LargePicture.make(copy.data, codec, cancelled);
            return new LargePick(PhotoEdit.name(title, "image/jpeg"), "image/jpeg", made.bytes, null, true,
                    original, made.width, made.height);
        } finally {
            copy.data.release();
        }
    }

    /** What the confirmation says about a picture that was made smaller. */
    String smaller(String before) {
        return picture == null ? null : "Made smaller to " + width + " \u00d7 " + height + " from " + before + ".";
    }

    /**
     * The most that is read of a picked file for a chat that takes {@code limit}. A picture is made smaller
     * first, so the chat's limit is not about the picked one.
     */
    static long readable(String mime, long limit) {
        return mime != null && mime.startsWith("image/") ? LargeAttachment.ENCRYPTED : limit;
    }

    /** Why a file cannot be made ready, in words for the person, or null for giving up. */
    static String refusal(Throwable failure, long limit) {
        if (failure instanceof LargeAttachment.Cancelled) return null;
        if (failure instanceof LargeAttachment.TooLarge)
            return "Files up to " + limit / 1_000_000 + " MB can be sent here";
        if (failure instanceof LargeAttachment.NoRoom) return "Not enough free space to send this file";
        if (failure instanceof LargePicture.Moving) return "Animated pictures over 8 MB can\u2019t be sent";
        if (failure instanceof LargePicture.Unreadable)
            return "This picture can\u2019t be made smaller, so it wasn\u2019t sent";
        if (failure instanceof OutOfMemoryError) return "Not enough memory to open this file";
        return "This file could not be read";
    }
}
