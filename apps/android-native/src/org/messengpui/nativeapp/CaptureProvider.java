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
    public static final String AUTHORITY = "org.messengpui.nativeapp.capture";
    private static final String PHOTO = "photo", VIDEO = "video";

    /** The fixed path for this capture kind. */
    static String pathFor(boolean video) { return video ? VIDEO : PHOTO; }

    /** True only for the two fixed paths; anything else, including traversal, is refused. */
    static boolean knownPath(String path) { return PHOTO.equals(path) || VIDEO.equals(path); }

    /** The content URI the camera app writes to. */
    static Uri uri(boolean video) { return Uri.parse("content://" + AUTHORITY + "/" + pathFor(video)); }

    /** The one cache file behind {@code uri}, or null for any other path. */
    static File file(Context context, Uri uri) {
        String path = uri == null ? null : uri.getPath();
        if (!knownPath(path)) return null;
        return new File(context.getCacheDir(), CameraCapture.fileName(VIDEO.equals(path)));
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
        boolean read = mode != null && mode.contains("r");
        boolean write = mode != null && mode.contains("w");
        int flags;
        if (read && write) flags = ParcelFileDescriptor.MODE_READ_WRITE;
        else if (write) {
            flags = ParcelFileDescriptor.MODE_WRITE_ONLY | ParcelFileDescriptor.MODE_CREATE;
            if (mode.contains("t")) flags |= ParcelFileDescriptor.MODE_TRUNCATE;
            if (mode.contains("a")) flags |= ParcelFileDescriptor.MODE_APPEND;
        } else flags = ParcelFileDescriptor.MODE_READ_ONLY;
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