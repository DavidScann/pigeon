package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.graphics.Bitmap;
import android.graphics.ImageDecoder;
import android.graphics.BitmapFactory;
import android.graphics.drawable.Animatable;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.Drawable;
import android.os.Build;
import android.util.LruCache;

import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;
import android.widget.GridView;
import android.widget.ImageView;
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.List;
import java.util.Arrays;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;

/**
 * A grid of the account's recent stickers. Each one is fetched through the session off the main thread and kept
 * in a small memory cache only; nothing is written to disk. Tapping one hands its bytes to {@link Host#picked},
 * which asks for confirmation before anything is sent.
 */
final class StickerTray {
    interface Host {
        /** The running session for this account, or 0. */
        long handle();
        boolean catalogOnly();
        /** Main thread. The caller owns the prepared preview and clears the upload bytes. */
        void picked(StickerRecents.Entry entry, Selection selection);
        void note(String text);
    }

    private static final int EDGE_DP = 84;
    private final Activity activity;
    private final Host host;
    private final ThreadPoolExecutor loader = new ThreadPoolExecutor(2, 2, 5, TimeUnit.SECONDS,
            new ArrayBlockingQueue<>(48), new ThreadPoolExecutor.AbortPolicy());
    // At most 24 first frames at <=192px. Only a few small animated sources stay
    // live. A selected sticker can still play in the larger confirmation dialog.
    static final int CACHE_BYTES = 4 * 1024 * 1024;
    private static final int ANIMATIONS = 4;
    static int gridEdge(int pixels) { return Math.max(1, Math.min(192, pixels)); }
    static boolean animate(int sdk, int length) { return sdk >= 28 && length > 0 && length <= 128 * 1024; }

    private final LruCache<String,Bitmap> cache = new LruCache<String,Bitmap>(CACHE_BYTES) {
        @Override protected int sizeOf(String key, Bitmap value) { return value.getAllocationByteCount(); }
    };
    private final LruCache<String,Drawable> animations = new LruCache<String,Drawable>(ANIMATIONS) {
        @Override protected void entryRemoved(boolean evicted, String key, Drawable old, Drawable next) {
            stop(old);
            for (java.util.Map.Entry<ImageView,String> item : bound.entrySet()) {
                ImageView cell = item.getKey();
                if (cell != null && old == cell.getDrawable()) cell.setImageBitmap(cache.get(key));
            }
        }
    };
    private final java.util.Set<String> visible = ConcurrentHashMap.newKeySet();
    private boolean choosing;
    private final ThreadPoolExecutor selection = new ThreadPoolExecutor(1, 1, 5, TimeUnit.SECONDS,
            new ArrayBlockingQueue<>(1), new ThreadPoolExecutor.AbortPolicy());
    private final java.util.Set<String> loading = new java.util.HashSet<>();
    private final java.util.Map<ImageView,String> bound = new java.util.WeakHashMap<>();
    private volatile boolean closed;

    StickerTray(Activity activity, Host host) {
        this.activity = activity;
        this.host = host;
        loader.allowCoreThreadTimeOut(true);
        selection.allowCoreThreadTimeOut(true);
    }

    private int dp(int n) { return Math.round(activity.getResources().getDisplayMetrics().density * n); }
    private static String key(StickerRecents.Entry e) { return e.thread + "\n" + e.id; }

    /** The dialog for this list. Call {@link #close} when it goes away. */
    AlertDialog build(List<StickerRecents.Entry> list) {
        AlertDialog.Builder builder = new AlertDialog.Builder(activity).setTitle("Stickers").setNegativeButton("Close", null);
        if (list.isEmpty()) {
            builder.setMessage(host.catalogOnly() ? "Recent Messenger stickers from chats without end-to-end encryption appear here."
                    : "Stickers you send or receive appear here.");
            return builder.create();
        }
        final List<StickerRecents.Entry> entries = new ArrayList<>(list);
        GridView grid = new GridView(activity);
        grid.setColumnWidth(dp(EDGE_DP));
        grid.setNumColumns(GridView.AUTO_FIT);
        grid.setStretchMode(GridView.STRETCH_COLUMN_WIDTH);
        grid.setPadding(dp(8), dp(8), dp(8), dp(8));
        grid.setAdapter(new BaseAdapter() {
            public int getCount() { return entries.size(); }
            public Object getItem(int i) { return entries.get(i); }
            public long getItemId(int i) { return i; }
            public View getView(int i, View recycled, ViewGroup parent) {
                ImageView cell = recycled == null ? new ImageView(activity) : (ImageView) recycled;
                cell.setLayoutParams(new GridView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(EDGE_DP)));
                cell.setScaleType(ImageView.ScaleType.FIT_CENTER);
                cell.setPadding(dp(4), dp(4), dp(4), dp(4));
                cell.setContentDescription("Sticker " + (i + 1));
                bind(cell, entries.get(i));
                return cell;
            }
        });
        grid.setOnItemClickListener((parent, view, index, id) -> choose(entries.get(index)));
        builder.setView(grid);
        return builder.create();
    }

    private void bind(ImageView cell, StickerRecents.Entry entry) {
        String key = key(entry);
        String previous = bound.put(cell, key);
        if (previous != null && !previous.equals(key) && !bound.containsValue(previous)) {
            visible.remove(previous);
            stop(cell.getDrawable());
        }
        visible.add(key);
        Bitmap saved = cache.get(key);
        Drawable animation = animations.get(key);
        if (animation != null) { show(cell, animation); return; }
        if (saved != null) { cell.setImageBitmap(saved); return; }
        cell.setImageResource(android.R.drawable.ic_menu_gallery);
        long session = host.handle();
        if (closed || session == 0 || !loading.add(key)) return;
        int edge = gridEdge(dp(EDGE_DP));
        try {
            loader.execute(() -> {
                Bitmap decoded = null;
                Drawable motion = null;
                byte[] data = null;
                try {
                    if (!closed && visible.contains(key) && session == host.handle()) {
                        data = NativeWebSession.stickerNative(session, entry.thread, entry.id);
                        if (data != null && !closed && visible.contains(key)) {
                            decoded = WebChatTools.sample(data, edge);
                            if (decoded != null && animate(Build.VERSION.SDK_INT, data.length)) {
                                Drawable image = Animated.decode(data, edge);
                                if (image instanceof Animatable) motion = image;
                            }
                        }
                    }
                } catch (RuntimeException | java.io.IOException | LinkageError | OutOfMemoryError ignored) {
                    // Keep the first frame if the animation decoder was unavailable.
                } finally {
                    // AnimatedImageDrawable continues reading the buffer until it is collected.
                    if (data != null && motion == null) Arrays.fill(data, (byte)0);
                }
                Bitmap result = decoded;
                Drawable active = motion;
                activity.runOnUiThread(() -> {
                    loading.remove(key);
                    if (closed || !visible.contains(key) || session != host.handle()) return;
                    if (result != null) cache.put(key, result);
                    if (active != null) animations.put(key, active);
                    for (java.util.Map.Entry<ImageView,String> item : bound.entrySet()) {
                        ImageView view = item.getKey();
                        if (view == null || !key.equals(item.getValue())) continue;
                        if (active != null) show(view, active);
                        else if (result != null) view.setImageBitmap(result);
                        else {
                            view.setImageResource(android.R.drawable.ic_menu_report_image);
                            view.setContentDescription("Sticker unavailable");
                        }
                    }
                });
            });
        } catch (RejectedExecutionException full) { loading.remove(key); }
    }

    private static void stop(Drawable image) {
        if (image instanceof Animatable) ((Animatable) image).stop();
    }

    private static void show(ImageView cell, Drawable image) {
        cell.setImageDrawable(image);
        if (image instanceof Animatable && !((Animatable) image).isRunning()) ((Animatable) image).start();
    }

    static final class Selection {
        final byte[] data;
        final Drawable preview;
        final int width, height;
        Selection(byte[] data, Drawable preview, int width, int height) {
            this.data = data;
            this.preview = preview;
            this.width = width;
            this.height = height;
        }
        void clear() { stop(preview); Arrays.fill(data, (byte)0); }
    }

    private void choose(StickerRecents.Entry entry) {
        if (closed || choosing) return;
        long session = host.handle();
        if (session == 0) { host.note("Reconnect to use stickers"); return; }
        boolean catalog = host.catalogOnly();
        choosing = true;
        try {
            // A deliberate selection does not wait behind every thumbnail in the tray.
            selection.execute(() -> {
                byte[] data = null;
                Selection ready = null;
                try {
                    if (!closed && session == host.handle()) data = NativeWebSession.stickerNative(session, entry.thread, entry.id);
                    if (!closed && data != null && (catalog || isWebp(data))) {
                        BitmapFactory.Options bounds = new BitmapFactory.Options();
                        bounds.inJustDecodeBounds = true;
                        BitmapFactory.decodeByteArray(data, 0, data.length, bounds);
                        if (validDimensions(bounds.outWidth, bounds.outHeight)) {
                            Drawable image = decodeSelection(data);
                            if (image != null) ready = new Selection(data, image, bounds.outWidth, bounds.outHeight);
                        }
                    }
                } catch (RuntimeException | LinkageError | OutOfMemoryError ignored) {
                } finally { if (ready == null && data != null) Arrays.fill(data, (byte)0); }
                Selection result = ready;
                activity.runOnUiThread(() -> {
                    choosing = false;
                    if (closed || session != host.handle() || catalog != host.catalogOnly()
                            || activity.isFinishing() || activity.isDestroyed()) {
                        if (result != null) result.clear();
                    } else if (result == null) host.note("That sticker is not available");
                    else host.picked(entry, result);
                });
            });
        } catch (RejectedExecutionException busy) { choosing = false; host.note("Try again in a moment"); }
    }

    static boolean validDimensions(int width, int height) {
        return width > 0 && height > 0 && width <= 32768 && height <= 32768;
    }

    static boolean isWebp(byte[] data) {
        return data != null && data.length > 12 && data[0] == 'R' && data[1] == 'I' && data[2] == 'F' && data[3] == 'F'
                && data[8] == 'W' && data[9] == 'E' && data[10] == 'B' && data[11] == 'P';
    }

    private Drawable decodeSelection(byte[] data) {
        if (Build.VERSION.SDK_INT >= 28) {
            // Upload bytes are cleared on dismissal. Give the decoder its own immutable source.
            try { return Animated.decode(data.clone(), 480); }
            catch (java.io.IOException | RuntimeException ignored) { }
        }
        Bitmap bitmap = WebChatTools.sample(data, 480);
        return bitmap == null ? null : new BitmapDrawable(activity.getResources(), bitmap);
    }

    /** Stops the animations and drops everything held in memory. */
    void close() {
        closed = true;
        loader.shutdownNow();
        selection.shutdownNow();
        visible.clear();
        for (ImageView cell : bound.keySet()) if (cell != null) cell.setImageDrawable(null);
        bound.clear();
        animations.evictAll();
        cache.evictAll();
    }

    // Keep references to newer framework classes out of the API 26 path.
    private static final class Animated {
        static Drawable decode(byte[] data, int edge) throws java.io.IOException {
            return ImageDecoder.decodeDrawable(ImageDecoder.createSource(ByteBuffer.wrap(data)), (decoder, info, source) -> {
                int width = info.getSize().getWidth(), height = info.getSize().getHeight();
                if (!validDimensions(width, height)) throw new IllegalArgumentException();
                int big = Math.max(width, height);
                if (big > edge) decoder.setTargetSampleSize((big + edge - 1) / edge);
            });
        }
    }
}
