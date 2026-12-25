package org.messengpui.nativeapp;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import java.io.File;
import java.io.FileNotFoundException;

/**
 * Exposes the single camera-capture cache file to the camera app for writing and back to this app
 * for reading. Not exported; the write grant comes from the capture intent's URI-permission flag, the
 * same pattern FileProvider uses. Only the two fixed paths exist; every other path, mode and verb is
 * refused. The path mapping is a pure static so host tests can check it without a device.
 */
public final class CaptureProvider extends ContentProvider {
    public static final String AUTHORITY = "moe.saltcute.messenger.rs.capture";
    private static final String PHOTO = "photo", VIDEO = "video";

    /** The fixed path for this capture kind. */
    static String pathFor(boolean video) { return video ? VIDEO : PHOTO; }

    /** True only for the two fixed paths; anything else, including traversal, is refused. */
    static boolean knownPath(String path) { return PHOTO.equals(path) || VIDEO.equals(path); }

    /** Uri.getEncodedPath includes the leading slash. Accept only the exact
     * encoded path we generate, without decoding aliases or extra segments. */
    static String capturePath(String scheme, String authority, String encodedPath, String query, String fragment) {
        if (!"content".equals(scheme) || !AUTHORITY.equals(authority) || query != null || fragment != null
                || encodedPath == null || !encodedPath.startsWith("/")) return null;
        String path = encodedPath.substring(1);
        return knownPath(path) ? path : null;
    }

    /** Restrict the provider to the Android read and camera output modes. */
    static int fileMode(String mode) {
        if ("r".equals(mode)) return ParcelFileDescriptor.MODE_READ_ONLY;
        int create = ParcelFileDescriptor.MODE_CREATE;
        if ("w".equals(mode) || "wt".equals(mode))
            return create | ParcelFileDescriptor.MODE_WRITE_ONLY | ParcelFileDescriptor.MODE_TRUNCATE;
        if ("rw".equals(mode)) return create | ParcelFileDescriptor.MODE_READ_WRITE;
        if ("rwt".equals(mode)) return create | ParcelFileDescriptor.MODE_READ_WRITE | ParcelFileDescriptor.MODE_TRUNCATE;
        return -1;
    }

    /** The content URI the camera app writes to. */
    static Uri uri(boolean video) { return Uri.parse("content://" + AUTHORITY + "/" + pathFor(video)); }

    /** Whether this is a capture of ours, rather than something another app offers. */
    static boolean owns(Uri uri) {
        return uri != null && capturePath(uri.getScheme(), uri.getEncodedAuthority(), uri.getEncodedPath(),
                uri.getEncodedQuery(), uri.getEncodedFragment()) != null;
    }

    /** The one cache file behind {@code uri}, or null for any other path. */
    static File file(Context context, Uri uri) {
        if (context == null || uri == null) return null;
        String path = capturePath(uri.getScheme(), uri.getEncodedAuthority(), uri.getEncodedPath(),
                uri.getEncodedQuery(), uri.getEncodedFragment());
        if (path == null) return null;
        File root = context.getCacheDir();
        return root == null ? null : new File(root, CameraCapture.fileName(VIDEO.equals(path)));
    }

    /** Deletes the capture file behind {@code uri}. Best effort; never throws. */
    static void discard(Context context, Uri uri) {
        try {
            File file = file(context, uri);
            if (file != null) file.delete();
        } catch (RuntimeException ignored) { }
    }

    @Override public boolean onCreate() { return true; }

    @Override public String getType(Uri uri) {
        File file = file(getContext(), uri);
        if (file == null) return null;
        return CameraCapture.mimeFor(file.getName().endsWith(".mp4"));
    }

    @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        File file = file(getContext(), uri);
        if (file == null) throw new FileNotFoundException("Unknown capture path");
        int flags = fileMode(mode);
        if (flags < 0) throw new FileNotFoundException("Unsupported capture mode");
        return ParcelFileDescriptor.open(file, flags);
    }

    @Override public Cursor query(Uri uri, String[] projection, String selection, String[] args, String sortOrder) {
        File file = file(getContext(), uri);
        if (file == null) return null;
        String[] columns = projection == null || projection.length == 0
                ? new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE} : projection;
        Object[] row = new Object[columns.length];
        for (int i = 0; i < columns.length; i++) {
            if (OpenableColumns.DISPLAY_NAME.equals(columns[i])) row[i] = file.getName();
            else if (OpenableColumns.SIZE.equals(columns[i])) row[i] = file.length();
        }
        MatrixCursor cursor = new MatrixCursor(columns);
        cursor.addRow(row);
        return cursor;
    }

    @Override public Uri insert(Uri uri, ContentValues values) { throw new UnsupportedOperationException(); }

    @Override public int update(Uri uri, ContentValues values, String selection, String[] args) {
        throw new UnsupportedOperationException();
    }

    @Override public int delete(Uri uri, String selection, String[] args) { throw new UnsupportedOperationException(); }

    @Override public int bulkInsert(Uri uri, ContentValues[] values) { throw new UnsupportedOperationException(); }
}