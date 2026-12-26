package org.messengpui.nativeapp;

import android.content.Context;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.net.Uri;
import android.os.Build;
import android.provider.OpenableColumns;
import java.io.IOException;
import java.io.InputStream;
import java.util.Arrays;

/**
 * Reads a file of this phone and gives it the form a chat takes: without its location and camera entries, within
 * the chat's limit, and with the small picture that goes beside it. Everything here is for a worker.
 */
final class MediaForms {
    private MediaForms() {}

    static final class Opened {
        final String title, mime;
        final byte[] raw;
        /** Whether {@link MediaCleaner} left nothing to warn about. */
        final boolean clean;
        Opened(String title, String mime, byte[] raw, boolean clean) {
            this.title = title; this.mime = mime; this.raw = raw; this.clean = clean;
        }
    }

    /** {@code read}, or its copy without location and camera entries, which replaces it and wipes it. */
    static Opened cleaned(String title, String mime, byte[] read) {
        byte[] send = read;
        try {
            MediaCleaner.Cleaned made = MediaCleaner.clean(read);
            if (made != null) send = made.bytes;
            return new Opened(title, mime, send, made != null && made.whole);
        } finally {
            if (send != read) Arrays.fill(read, (byte)0);
        }
    }

    /**
     * Reads a whole file from its provider, off the main thread, and takes its location and camera entries out.
     * Every file from this phone that is sent comes through here. {@code claimed} is a type to fall back on.
     */
    static Opened open(Context context, Uri uri, String claimed) throws IOException {
        Described file = describe(context, uri, claimed);
        try (InputStream in = context.getContentResolver().openInputStream(uri)) {
            if (in == null) throw new IOException();
            return cleaned(file.title, file.mime, AttachmentInput.read(in, file.size));
        }
    }

    /** What a provider says of a file. The size is -1 when it does not. */
    static final class Described {
        final String title, mime;
        final long size;
        Described(String title, String mime, long size) {
            this.title = title; this.mime = mime; this.size = size;
        }
    }

    static Described describe(Context context, Uri uri, String claimed) {
        String mime = ShareInput.mime(context.getContentResolver().getType(uri), claimed), title = "Attachment";
        long expected = -1;
        try (Cursor c = context.getContentResolver().query(uri,
                new String[]{OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE},null,null,null)) {
            if (c != null && c.moveToFirst()) {
                int label = c.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                int size = c.getColumnIndex(OpenableColumns.SIZE);
                if (label >= 0 && !c.isNull(label)) title = safeName(c.getString(label));
                if (size >= 0 && !c.isNull(size)) expected = c.getLong(size);
            }
        } catch (RuntimeException unavailable) { expected = -1; }
        return new Described(title, mime, expected);
    }

    /** Worker only. One large picked file, copied and, for a picture, made smaller. */
    static LargePick readLarge(Context context, Uri uri, Described file, long limit, boolean sealed, LargeAttachment.Watch watch)
            throws IOException {
        try (InputStream in = context.getContentResolver().openInputStream(uri)) {
            if (in == null) throw new IOException();
            return LargePick.read(in, file.size, file.title, file.mime, MediaFiles.in(context.getNoBackupFilesDir()),
                    limit, sealed, PictureCodec.ANDROID, watch);
        }
    }

    /** The form of a large file that is sent from disk. Takes over what {@code pick} holds. Worker only. */
    static NativeSendFlow.File diskForm(String name, String mime, MediaData data, boolean encrypted)
            throws IOException {
        return diskForm(name, mime, data, encrypted, null);
    }

    /** {@code preview}, when given, gets the first picture of a video. */
    static NativeSendFlow.File diskForm(String name, String mime, MediaData data, boolean encrypted, Bitmap[] preview)
            throws IOException {
        boolean made = false;
        try {
            Movie movie = "video/mp4".equals(mime) ? movie(ChatPlayer.source(data)) : null;
            byte[] thumbnail = encrypted && movie != null && movie.preview != null
                    ? GifTranscoder.still(movie.preview) : new byte[0];
            NativeSendFlow.File file = new NativeSendFlow.File(name, mime, data,
                    movie == null ? 0 : movie.width, movie == null ? 0 : movie.height, thumbnail);
            if (preview != null && movie != null) preview[0] = movie.preview;
            made = true;
            return file;
        } finally {
            if (!made) data.release();
        }
    }

    /** Worker only. Never fall back to sending the full file after the user chose a smaller one. */
    static NativeSendFlow.File standardPhoto(Context context, byte[] raw, String name, String mime, boolean encrypted)
            throws Exception {
        PhotoRender.Made scaled = PhotoRender.standard(raw, mime);
        if (scaled == null) throw new IOException("Photo did not fit");
        Opened photo = cleaned(PhotoEdit.name(name, scaled.type), scaled.type, scaled.bytes);
        try {
            if (!photo.clean) throw new IOException("Photo metadata could not be removed");
            Encoded encoded = encode(context, photo.raw, photo.title, photo.mime, encrypted, false, false);
            if (encoded.preview != null) encoded.preview.recycle();
            return encoded.file;
        } catch (Exception | LinkageError | OutOfMemoryError failed) {
            Arrays.fill(photo.raw, (byte) 0);
            throw failed;
        }
    }

    /** A file that must be a picture, sent under the type its own bytes show. */
    static Opened picture(Context context, Uri uri) throws IOException {
        Opened read = open(context, uri, null);
        String type = MediaCleaner.imageType(read.raw);
        if (type != null) return new Opened(read.title, type, read.raw, read.clean);
        Arrays.fill(read.raw, (byte)0);
        throw new IOException("Not a picture");
    }

    static final class Encoded {
        final NativeSendFlow.File file;
        final Bitmap preview;
        Encoded(NativeSendFlow.File file, Bitmap preview) { this.file = file; this.preview = preview; }
    }

    /**
     * The form of a file one route accepts, with its first frame. Runs off the main thread. {@code raw} is left as
     * it is, and the result shares it unless a GIF was converted.
     *
     * @param loop whether an MP4 plays as a looping GIF
     */
    static Encoded encode(Context context, byte[] raw, String title, String mime, boolean encrypted, boolean sticker, boolean loop)
            throws Exception {
        // Only the encrypted route uses the looping MP4 flag. Plain uploads keep GIF bytes.
        // The GIF flag is explicit; the mime stays video/mp4 and is never used to infer it.
        if (!sticker && GifTranscoder.isGif(raw)) {
            if (encrypted) {
                GifTranscoder.Result made = GifTranscoder.transcode(context, raw);
                return new Encoded(new NativeSendFlow.File(gifName(title), "video/mp4", made.mp4, false, true,
                        Math.max(0,made.width), Math.max(0,made.height), made.thumbnail), made.preview);
            }
            mime = "image/gif";
        }
        Bitmap picture = mime.startsWith("image/") ? WebChatTools.sample(raw,480) : null;
        if (mime.startsWith("image/") && picture == null) throw new IOException();
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        if (picture != null) BitmapFactory.decodeByteArray(raw,0,raw.length,bounds);
        // The size as shown, like the thumbnail.
        if (picture != null && ViewerRegion.turned(MediaCleaner.turn(raw))) {
            int width = bounds.outWidth;
            bounds.outWidth = bounds.outHeight;
            bounds.outHeight = width;
        }
        if ("video/mp4".equals(mime)) {
            Movie movie = movie(ChatPlayer.source(raw));
            bounds.outWidth = movie.width;
            bounds.outHeight = movie.height;
            picture = movie.preview;
        }
        byte[] thumbnail = !encrypted || picture == null ? new byte[0]
                : "video/mp4".equals(mime) ? GifTranscoder.still(picture) : GifTranscoder.jpeg(picture);
        return new Encoded(new NativeSendFlow.File(title,mime,raw,sticker,encrypted && loop && "video/mp4".equals(mime),
                Math.max(0,bounds.outWidth),Math.max(0,bounds.outHeight),thumbnail), picture);
    }

    /** A video's size as shown and its first picture. */
    static final class Movie {
        final int width, height;
        final Bitmap preview;
        Movie(int width, int height, Bitmap preview) {
            this.width = width; this.height = height; this.preview = preview;
        }
    }

    static Movie movie(android.media.MediaDataSource source) throws IOException {
        android.media.MediaMetadataRetriever meta = new android.media.MediaMetadataRetriever();
        try {
            meta.setDataSource(source);
            int[] dimensions = AttachmentExport.videoSize(
                    Integer.parseInt(meta.extractMetadata(android.media.MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH)),
                    Integer.parseInt(meta.extractMetadata(android.media.MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT)),
                    meta.extractMetadata(android.media.MediaMetadataRetriever.METADATA_KEY_VIDEO_ROTATION));
            return new Movie(dimensions[0], dimensions[1], videoPreview(meta, dimensions[0], dimensions[1]));
        } finally {
            try { meta.release(); }
            catch (Exception ignored) { /* Android 10 and later declare it. */ }
        }
    }

    /** "funny.gif" becomes "funny.mp4"; any other name just gets the new extension. */
    static String gifName(String title) {
        String base = title.replaceAll("(?i)\\.gif$", "");
        return safeName(base.equals("Attachment") ? "GIF" : base) + ".mp4";
    }

    static Bitmap videoPreview(android.media.MediaMetadataRetriever meta, int width, int height) {
        try {
            if (Build.VERSION.SDK_INT >= 27) {
                return meta.getScaledFrameAtTime(0, android.media.MediaMetadataRetriever.OPTION_CLOSEST_SYNC, 480, 480);
            }
            // API 26 has no scaled decode. Avoid allocating a full-resolution large movie frame.
            if ((long)width * height <= 512 * 512)
                return meta.getFrameAtTime(0, android.media.MediaMetadataRetriever.OPTION_CLOSEST_SYNC);
        } catch (RuntimeException | OutOfMemoryError ignored) { }
        return null;
    }

    static String safeName(String value) { return AttachmentExport.cleanName(value); }
}
