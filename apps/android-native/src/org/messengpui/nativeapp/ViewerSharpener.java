package org.messengpui.nativeapp;

import android.content.ComponentCallbacks2;
import android.content.Context;
import android.content.res.Configuration;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.BitmapRegionDecoder;
import android.graphics.Matrix;
import android.graphics.Rect;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.Drawable;
import android.media.ExifInterface;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.function.BooleanSupplier;

/**
 * Draws a zoomed still photo's visible part again from its file, over the base picture, once the fingers
 * rest. One background thread owns the region decoder, and at most one region bitmap is alive.
 * {@link ViewerRegion} decides. Made on the first zoom, so viewing without one allocates nothing. A file it
 * can't read, and a lack of memory, leave the base picture as it is. Main thread.
 */
final class ViewerSharpener implements ComponentCallbacks2 {
    private static final long SETTLE_MS = 150;

    /** One photo's decoder. */
    private static final class Photo {
        final byte[] data;
        /** Set once {@link #decoder}, or the refusal, has arrived on the main thread. */
        boolean ready, refused;
        volatile boolean dropped;
        /** Made and recycled on the worker. */
        BitmapRegionDecoder decoder;
        int width, height, orientation;

        Photo(byte[] data) { this.data = data; }
    }

    /** One decoded region. */
    private final class Tile implements MediaLoad.Resource {
        final ViewerRegion.Plan plan;
        final Bitmap bitmap;
        boolean shown;

        Tile(ViewerRegion.Plan plan, Bitmap bitmap) {
            this.plan = plan;
            this.bitmap = bitmap;
        }

        @Override public void release() {
            // Only one that was put on screen is taken off it, and that happens on the main thread.
            if (shown) picture.sharpen(null, null);
            shown = false;
            bitmap.recycle();
        }
    }

    private final Context context;
    private final MediaStage.Picture picture;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final MediaLoad<Tile> tiles = new MediaLoad<>(worker, main::post);
    private final Runnable settle = this::refresh;
    private Photo photo;
    /** The file on screen. */
    private byte[] data;
    private boolean touching, closed;

    ViewerSharpener(Context context, MediaStage.Picture picture) {
        this.context = context.getApplicationContext();
        this.picture = picture;
        this.context.registerComponentCallbacks(this);
    }

    /** A finger is down: what was asked for this view of the picture is no longer wanted. */
    void touched() {
        touching = true;
        main.removeCallbacks(settle);
        tiles.cancel();
    }

    /** The fingers left the picture, which is made from {@code file}. */
    void settled(byte[] file) {
        if (closed) return;
        touching = false;
        data = file;
        main.removeCallbacks(settle);
        main.postDelayed(settle, SETTLE_MS);
    }

    private void refresh() {
        if (closed || touching) return;
        Drawable drawable = picture.drawable();
        Bitmap base = drawable instanceof BitmapDrawable ? ((BitmapDrawable) drawable).getBitmap() : null;
        float shownWidth = base == null ? 0 : drawable.getBounds().width() * picture.zoom.drawScale();
        if (data == null || base == null || !picture.zoom.zoomed()
                || shownWidth <= base.getWidth() * ViewerRegion.ENLARGED) {
            release();
            return;
        }
        if (photo == null || photo.data != data) {
            byte[] file = data;
            release();
            data = file;
            open(photo = new Photo(file), base.getWidth(), base.getHeight());
            return;
        }
        if (!photo.ready || photo.refused) return;
        boolean turned = ViewerRegion.turned(photo.orientation);
        ViewerRegion.Plan plan = ViewerRegion.plan(picture.getWidth(), picture.getHeight(), picture.zoom.left(),
                picture.zoom.top(), shownWidth, drawable.getBounds().height() * picture.zoom.drawScale(),
                base.getWidth(), turned ? photo.height : photo.width, turned ? photo.width : photo.height);
        if (plan == null) {
            tiles.release();
            return;
        }
        Tile held = tiles.held();
        if (held != null && held.plan.covers(plan)) return;
        Photo from = photo;
        // Lets the old bitmap go before the next one is decoded.
        tiles.show(wanted -> decode(from, plan, wanted), tile -> attach(from, tile));
    }

    private void open(Photo opening, int baseWidth, int baseHeight) {
        worker.execute(() -> {
            if (opening.dropped) return;
            try {
                int orientation = ViewerRegion.orientation(Build.VERSION.SDK_INT, opening.data, tag(opening.data));
                if (orientation != 0) {
                    // Android keeps its own copy in memory; no file is written.
                    BitmapRegionDecoder decoder =
                            BitmapRegionDecoder.newInstance(opening.data, 0, opening.data.length, false);
                    opening.decoder = decoder;
                    opening.width = decoder.getWidth();
                    opening.height = decoder.getHeight();
                    boolean turned = ViewerRegion.turned(orientation);
                    if (ViewerRegion.sameShape(turned ? opening.height : opening.width,
                            turned ? opening.width : opening.height, baseWidth, baseHeight))
                        opening.orientation = orientation;
                }
            } catch (IOException | RuntimeException | LinkageError | OutOfMemoryError refused) {
                // The base picture stays.
            }
            main.post(() -> {
                if (photo != opening) return;
                opening.ready = true;
                opening.refused = opening.orientation == 0;
                if (opening.refused) recycle(opening);
                else refresh();
            });
        });
    }

    private static int tag(byte[] data) {
        if (ViewerRegion.format(data) != ViewerRegion.JPEG) return exif(data);
        // There the base is turned by WebChatTools.sample, which asks this.
        if (Build.VERSION.SDK_INT < 28) return MediaCleaner.turn(data);
        try {
            return new ExifInterface(new ByteArrayInputStream(data))
                    .getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL);
        } catch (IOException | RuntimeException unreadable) {
            return ExifInterface.ORIENTATION_NORMAL;
        }
    }

    /**
     * What ExifInterface reads of a HEIF, or of a PNG or WebP with EXIF data. 0 when it is not asked, as the
     * file needs no reading, or when it cannot say, which {@link ViewerRegion#orientation} leaves alone.
     */
    private static int exif(byte[] data) {
        if (!ViewerRegion.asks(Build.VERSION.SDK_INT, data)) return 0;
        try {
            return new ExifInterface(new ByteArrayInputStream(data))
                    .getAttributeInt(ExifInterface.TAG_ORIENTATION, 0);
        } catch (IOException | RuntimeException | LinkageError unreadable) {
            return 0;
        }
    }

    /** Worker only. Null means this file gets no sharper region. */
    private Tile decode(Photo from, ViewerRegion.Plan plan, BooleanSupplier wanted) {
        if (from.dropped || !wanted.getAsBoolean()) return null;
        int[] part = ViewerRegion.stored(from.orientation, plan.region(), from.width, from.height);
        BitmapFactory.Options options = new BitmapFactory.Options();
        options.inSampleSize = plan.sample;
        Bitmap bitmap = from.decoder.decodeRegion(new Rect(part[0], part[1], part[2], part[3]), options);
        return bitmap == null ? null : new Tile(plan, bitmap);
    }

    private void attach(Photo from, Tile tile) {
        if (photo != from) return;
        Drawable drawable = picture.drawable();
        if (tile == null || drawable == null) {
            from.refused = true;
            recycle(from);
            return;
        }
        int[] part = ViewerRegion.stored(from.orientation, tile.plan.region(), from.width, from.height);
        Matrix matrix = new Matrix();
        matrix.setValues(ViewerRegion.place(from.orientation, part, from.width, from.height, tile.bitmap.getWidth(),
                tile.bitmap.getHeight(), drawable.getBounds().width(), drawable.getBounds().height()));
        tile.shown = true;
        picture.sharpen(tile.bitmap, matrix);
    }

    private void recycle(Photo done) {
        // Queued behind any decode that still uses it.
        worker.execute(() -> {
            if (done.decoder != null) done.decoder.recycle();
            done.decoder = null;
        });
    }

    /** Lets go of the region and the decoder: zoomed out, another photo, or memory is short. */
    void release() {
        if (closed) return;
        main.removeCallbacks(settle);
        tiles.release();
        data = null;
        if (photo != null) {
            photo.dropped = true;
            recycle(photo);
            photo = null;
        }
    }

    void close() {
        if (closed) return;
        release();
        closed = true;
        tiles.close();
        worker.shutdown();
        context.unregisterComponentCallbacks(this);
    }

    @Override public void onTrimMemory(int level) { release(); }
    @Override public void onLowMemory() { release(); }
    @Override public void onConfigurationChanged(Configuration configuration) {}
}
