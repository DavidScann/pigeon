package org.messengpui.nativeapp;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.IOException;

/**
 * Lets the app a person picks in the share sheet read one file. Not exported: reading needs the grant that
 * travels with the share. It serves only the live address from {@link ShareOut}, read only.
 */
public final class SharedFileProvider extends ContentProvider {
    private static final ShareOut STORE = new ShareOut();

    /** The manifest names it after the package, so the offline test app can have its own. */
    static String authority(String packageName) { return packageName + ".share"; }

    private static File directory(Context context) { return new File(context.getCacheDir(), ShareOut.DIRECTORY); }

    /** Writes {@code data} and returns its address. Worker only. */
    static Uri publish(Context context, MediaData data, String name, String mime) throws IOException {
        Context app = context.getApplicationContext();
        synchronized (STORE) {
            if (MessengerSyncState.signingOut) throw new IOException("Signing out");
            clear(app);
            ShareOut.Live live = STORE.publish(directory(app), data, name, mime, System.currentTimeMillis());
            new Handler(Looper.getMainLooper()).postDelayed(() -> {
                synchronized (STORE) { if (STORE.holds(live.token)) clear(app); }
            }, ShareOut.LIFETIME_MS);
            return uri(app, live.token);
        }
    }

    /** {@link #clear}, only while {@code published} is still the file being shared. */
    static void drop(Context context, Uri published) {
        synchronized (STORE) {
            if (published.getLastPathSegment() != null && STORE.holds(published.getLastPathSegment())) clear(context);
        }
    }

    /** Ends the grant and deletes the file. Safe to call at any time. */
    static void clear(Context context) {
        synchronized (STORE) {
            try {
                context.revokeUriPermission(Uri.parse("content://" + authority(context.getPackageName())),
                        Intent.FLAG_GRANT_READ_URI_PERMISSION);
            } catch (RuntimeException ignored) { }
            STORE.erase(directory(context));
        }
    }

    private static Uri uri(Context context, String token) {
        return Uri.parse("content://" + authority(context.getPackageName()) + "/" + token);
    }

    private ShareOut.Live resolve(Uri uri) {
        Context context = getContext();
        if (uri == null || context == null) return null;
        return STORE.resolve(uri.getEncodedAuthority(), authority(context.getPackageName()), uri.getScheme(), uri.getEncodedPath(),
                uri.getEncodedQuery(), uri.getEncodedFragment(), System.currentTimeMillis());
    }

    @Override public boolean onCreate() {
        // A killed process can leave its file behind, and no address for it survives.
        Context context = getContext();
        if (context != null) {
            STORE.erase(directory(context));
            // Nor does anything survive that was reading a large attachment.
            MediaFiles.in(context.getNoBackupFilesDir()).sweep();
        }
        return true;
    }

    @Override public String getType(Uri uri) {
        ShareOut.Live live = resolve(uri);
        return live == null ? null : live.mime;
    }

    @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        ShareOut.Live live = resolve(uri);
        if (live == null || !"r".equals(mode)) throw new FileNotFoundException("Not shared");
        return ParcelFileDescriptor.open(live.file, ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override public Cursor query(Uri uri, String[] projection, String selection, String[] args, String sortOrder) {
        ShareOut.Live live = resolve(uri);
        if (live == null) return null;
        String[] columns = projection == null || projection.length == 0
                ? new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE} : projection;
        Object[] row = new Object[columns.length];
        for (int i = 0; i < columns.length; i++) {
            if (OpenableColumns.DISPLAY_NAME.equals(columns[i])) row[i] = live.name;
            else if (OpenableColumns.SIZE.equals(columns[i])) row[i] = live.file.length();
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
