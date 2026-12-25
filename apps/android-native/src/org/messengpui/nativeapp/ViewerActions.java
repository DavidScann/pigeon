package org.messengpui.nativeapp;

import android.annotation.TargetApi;
import android.app.Activity;
import android.content.ClipData;
import android.content.ComponentName;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.provider.MediaStore;
import java.io.IOException;
import java.io.OutputStream;

/** Save to the gallery and Share, for the open attachment and for message text. Nothing is sent to a server. */
final class ViewerActions {
    private static final String FOLDER = "Messenger-rs";

    private ViewerActions() {}

    /** Photos and videos, on Android 10 and later only: older versions would need a storage permission. */
    static boolean galleryAllowed(int sdk, int kind, String mime) {
        boolean shown = kind == NativeInbox.KIND_IMAGE || kind == NativeInbox.KIND_VIDEO;
        return sdk >= 29 && shown && mime != null && (mime.startsWith("image/") || mime.startsWith("video/"));
    }

    /** A new gallery entry that stays hidden until it is published. */
    interface Entry {
        OutputStream open() throws IOException;
        void publish() throws IOException;
        void discard();
    }

    /** Puts the whole file into an entry. */
    interface Body {
        void writeTo(OutputStream out) throws IOException;
    }

    /** Writes and publishes, or removes what was made. {@code data} stays the caller's. */
    static boolean write(Entry entry, byte[] data) { return fill(entry, out -> out.write(data)); }

    private static boolean fill(Entry entry, Body body) {
        boolean saved = false;
        try {
            try (OutputStream out = entry.open()) {
                if (out == null) return false;
                body.writeTo(out);
            }
            entry.publish();
            saved = true;
        } catch (IOException | RuntimeException | OutOfMemoryError failed) {
            // Told by the result.
        } finally {
            if (!saved) entry.discard();
        }
        return saved;
    }

    /** Worker only. */
    @TargetApi(29)
    static boolean saveToGallery(ContentResolver resolver, MediaData data, String name, String mime) {
        return saveToGallery(resolver, data::writeTo, name, mime);
    }

    /** As above, of whatever {@code body} writes. */
    @TargetApi(29)
    static boolean saveToGallery(ContentResolver resolver, Body body, String name, String mime) {
        final boolean video = mime.startsWith("video/");
        return fill(new Entry() {
            private Uri uri;

            @Override public OutputStream open() throws IOException {
                ContentValues values = new ContentValues();
                values.put(MediaStore.MediaColumns.DISPLAY_NAME, name);
                values.put(MediaStore.MediaColumns.MIME_TYPE, mime);
                values.put(MediaStore.MediaColumns.RELATIVE_PATH,
                        (video ? Environment.DIRECTORY_MOVIES : Environment.DIRECTORY_PICTURES) + "/" + FOLDER);
                values.put(MediaStore.MediaColumns.IS_PENDING, 1);
                uri = resolver.insert(video
                        ? MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
                        : MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY), values);
                if (uri == null) throw new IOException("No gallery entry");
                return resolver.openOutputStream(uri, "w");
            }

            @Override public void publish() throws IOException {
                ContentValues values = new ContentValues();
                values.put(MediaStore.MediaColumns.IS_PENDING, 0);
                if (resolver.update(uri, values, null, null) != 1) throw new IOException("Not published");
            }

            @Override public void discard() {
                if (uri == null) return;
                try { resolver.delete(uri, null, null); }
                catch (RuntimeException ignored) { /* A pending entry stays hidden and Android expires it. */ }
            }
        }, body);
    }

    /** The share sheet for one file already published by {@link SharedFileProvider}. Only the chosen app reads it. */
    static void shareFile(Activity activity, Uri uri, String mime, String name) {
        Intent send = new Intent(Intent.ACTION_SEND).setType(mime)
                .putExtra(Intent.EXTRA_STREAM, uri)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        send.setClipData(ClipData.newRawUri(name, uri));
        choose(activity, send, Intent.FLAG_GRANT_READ_URI_PERMISSION);
    }

    static void shareText(Activity activity, String text) {
        choose(activity, new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text), 0);
    }

    private static void choose(Activity activity, Intent send, int flags) {
        Intent chooser = Intent.createChooser(send, "Share").addFlags(flags);
        // Sharing back into this app is what Forward is for.
        chooser.putExtra(Intent.EXTRA_EXCLUDE_COMPONENTS,
                new ComponentName[] {new ComponentName(activity, ShareActivity.class)});
        activity.startActivity(chooser);
    }

    static boolean gallerySupported() { return Build.VERSION.SDK_INT >= 29; }
}
