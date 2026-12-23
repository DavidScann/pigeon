package org.messengpui.nativeapp;

import android.content.ContentResolver;
import android.content.ContentUris;
import android.content.Context;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.media.MediaMetadataRetriever;
import android.media.ThumbnailUtils;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.CancellationSignal;
import android.provider.MediaStore;
import android.util.Size;
import java.text.DateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/** The phone's own gallery, read only: pages of ids from MediaStore and Android's thumbnails. Workers only. */
final class GallerySource implements GalleryModel.Source {
    private static final String TYPE = MediaStore.Files.FileColumns.MEDIA_TYPE;
    private static final String MEDIA = TYPE + " IN (" + MediaStore.Files.FileColumns.MEDIA_TYPE_IMAGE + ","
            + MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO + ")";
    private static final String NEWEST = MediaStore.MediaColumns._ID + " DESC";

    private final ContentResolver resolver;
    /** Not every Android before 11 lets this collection be asked for a length. */
    private boolean lengths = true;

    GallerySource(Context context) { resolver = context.getApplicationContext().getContentResolver(); }

    private static Uri files() { return MediaStore.Files.getContentUri("external"); }

    /** The address of one item, in the collection of its kind. */
    static Uri uri(GalleryModel.Item item) {
        return ContentUris.withAppendedId(item.video ? MediaStore.Video.Media.EXTERNAL_CONTENT_URI
                : MediaStore.Images.Media.EXTERNAL_CONTENT_URI, item.id);
    }

    @Override public List<GalleryModel.Item> page(long before, int limit) {
        try {
            try { return read(before, limit, lengths); }
            catch (IllegalArgumentException | android.database.sqlite.SQLiteException unknownColumn) {
                if (!lengths) throw unknownColumn;
                lengths = false;
                return read(before, limit, false);
            }
        } catch (RuntimeException unavailable) {
            return null;
        }
    }

    private List<GalleryModel.Item> read(long before, int limit, boolean length) {
        String[] columns = length
                ? new String[]{MediaStore.MediaColumns._ID, TYPE, MediaStore.MediaColumns.DATE_ADDED, "duration"}
                : new String[]{MediaStore.MediaColumns._ID, TYPE, MediaStore.MediaColumns.DATE_ADDED};
        String where = MEDIA + " AND " + MediaStore.MediaColumns._ID + " < " + before;
        List<GalleryModel.Item> found = new ArrayList<>(limit);
        DateFormat date = DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT);
        try (Cursor cursor = query(columns, where, limit)) {
            if (cursor == null) return null;
            while (found.size() < limit && cursor.moveToNext()) {
                boolean video = cursor.getInt(1) == MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO;
                String lasts = video && length ? GalleryModel.length(cursor.getLong(3)) : "";
                found.add(new GalleryModel.Item(cursor.getLong(0), video, lasts,
                        (video ? "Video, " : "Photo, ") + date.format(new Date(cursor.getLong(2) * 1000))));
            }
        }
        return found;
    }

    private Cursor query(String[] columns, String where, int limit) {
        // Android 11 refuses a limit inside the order, and before it the media store ignores the other way.
        if (Build.VERSION.SDK_INT < 30)
            return resolver.query(files(), columns, where, null, NEWEST + " LIMIT " + limit);
        Bundle how = new Bundle();
        how.putString(ContentResolver.QUERY_ARG_SQL_SELECTION, where);
        how.putString(ContentResolver.QUERY_ARG_SQL_SORT_ORDER, NEWEST);
        how.putInt(ContentResolver.QUERY_ARG_LIMIT, limit);
        return resolver.query(files(), columns, how, null);
    }

    @Override public Set<Long> present(long[] ids) {
        StringBuilder where = new StringBuilder(MediaStore.MediaColumns._ID).append(" IN (");
        for (int i = 0; i < ids.length; i++) where.append(i == 0 ? "" : ",").append(ids[i]);
        try (Cursor cursor = resolver.query(files(), new String[]{MediaStore.MediaColumns._ID},
                where.append(')').toString(), null, null)) {
            if (cursor == null) return null;
            Set<Long> found = new HashSet<>();
            while (cursor.moveToNext()) found.add(cursor.getLong(0));
            return found;
        } catch (RuntimeException unavailable) {
            return null;
        }
    }

    /**
     * A square thumbnail of at most {@code side} pixels, or null. Also fills in the length of a video that the
     * page could not say.
     */
    @SuppressWarnings("deprecation")
    Bitmap thumbnail(GalleryModel.Item item, int side, CancellationSignal cancel) {
        try {
            if (item.video && item.length.isEmpty() && !lengths) item.length = lengthOf(uri(item));
            Bitmap made;
            if (Build.VERSION.SDK_INT >= 29) {
                made = resolver.loadThumbnail(uri(item), new Size(side, side), cancel);
            } else if (item.video) {
                made = MediaStore.Video.Thumbnails.getThumbnail(resolver, item.id,
                        MediaStore.Video.Thumbnails.MINI_KIND, null);
            } else {
                made = MediaStore.Images.Thumbnails.getThumbnail(resolver, item.id,
                        MediaStore.Images.Thumbnails.MINI_KIND, null);
            }
            if (made == null || cancel.isCanceled()) return null;
            // Android may hand out something larger than asked for.
            if (made.getWidth() <= side && made.getHeight() <= side) return made;
            return ThumbnailUtils.extractThumbnail(made, side, side);
        } catch (Exception | OutOfMemoryError unreadable) {
            return null;
        }
    }

    private String lengthOf(Uri uri) {
        MediaMetadataRetriever reader = new MediaMetadataRetriever();
        try (android.content.res.AssetFileDescriptor file = resolver.openAssetFileDescriptor(uri, "r")) {
            if (file == null) return "";
            reader.setDataSource(file.getFileDescriptor());
            String millis = reader.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION);
            return millis == null ? "" : GalleryModel.length(Long.parseLong(millis));
        } catch (Exception unreadable) {
            return "";
        } finally {
            try { reader.release(); } catch (Exception ignored) { /* Nothing left to do. */ }
        }
    }
}
