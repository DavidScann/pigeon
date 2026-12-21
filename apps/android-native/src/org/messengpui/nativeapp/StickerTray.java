package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.graphics.Bitmap;
import android.graphics.ImageDecoder;
import android.graphics.drawable.Animatable;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.Drawable;
import android.os.Build;
import android.util.LruCache;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;
import android.widget.GridView;
import android.widget.ImageView;
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.List;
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
        /** Main thread. {@code webp} is the sticker as downloaded; the caller owns and later clears it. */
        void picked(StickerRecents.Entry entry, byte[] webp);
        void note(String text);
    }

    private static final int EDGE_DP = 84;
    private final Activity activity;
    private final Host host;
    private final ThreadPoolExecutor loader = new ThreadPoolExecutor(2, 2, 5, TimeUnit.SECONDS,
            new ArrayBlockingQueue<>(48), new ThreadPoolExecutor.AbortPolicy());
    private final LruCache<String,Drawable> cache = new LruCache<>(30);
    private final java.util.Set<String> loading = new java.util.HashSet<>();
    private final java.util.Map<ImageView,String> bound = new java.util.WeakHashMap<>();
    private volatile boolean closed;

    StickerTray(Activity activity, Host host) {
        this.activity = activity;
        this.host = host;
        loader.allowCoreThreadTimeOut(true);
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
        bound.put(cell, key);
        Drawable saved = cache.get(key);
        if (saved != null) { show(cell, saved); return; }
        cell.setImageDrawable(null);
        long session = host.handle();
        if (session == 0 || !loading.add(key)) return;
        try {
            loader.execute(() -> {
                Drawable decoded = null;
                try {
                    if (!closed && session == host.handle()) {
                        byte[] data = NativeWebSession.mediaNative(session, entry.thread, entry.id);
                        if (data != null) decoded = decode(data, dp(EDGE_DP) * 2);
                    }
                } catch (RuntimeException | java.io.IOException ignored) { }
                Drawable result = decoded;
                activity.runOnUiThread(() -> {
                    loading.remove(key);
                    if (closed || result == null || session != host.handle()) return;
                    cache.put(key, result);
                    for (java.util.Map.Entry<ImageView,String> item : bound.entrySet()) {
                        if (key.equals(item.getValue())) show(item.getKey(), result);
                    }
                });
            });
        } catch (RejectedExecutionException full) { loading.remove(key); }
    }

    private static void show(ImageView cell, Drawable image) {
        cell.setImageDrawable(image);
        if (image instanceof Animatable && !((Animatable) image).isRunning()) ((Animatable) image).start();
    }

    private void choose(StickerRecents.Entry entry) {
        long session = host.handle();
        if (session == 0) { host.note("Reconnect to use stickers"); return; }
        try {
            loader.execute(() -> {
                byte[] data = null;
                try { if (!closed && session == host.handle()) data = NativeWebSession.mediaNative(session, entry.thread, entry.id); }
                catch (RuntimeException ignored) { }
                byte[] result = data;
                activity.runOnUiThread(() -> {
                    if (closed || session != host.handle()) {
                        if (result != null) java.util.Arrays.fill(result, (byte)0);
                        return;
                    }
                    if (result == null || !host.catalogOnly() && !isWebp(result)) {
                        if (result != null) java.util.Arrays.fill(result, (byte)0);
                        host.note("That sticker is not available");
                    } else host.picked(entry, result);
                });
            });
        } catch (RejectedExecutionException busy) { host.note("Try again in a moment"); }
    }

    static boolean isWebp(byte[] data) {
        return data != null && data.length > 12 && data[0] == 'R' && data[1] == 'I' && data[2] == 'F' && data[3] == 'F'
                && data[8] == 'W' && data[9] == 'E' && data[10] == 'B' && data[11] == 'P';
    }

    private Drawable decode(byte[] data, int edge) throws java.io.IOException {
        if (Build.VERSION.SDK_INT >= 28) return Animated.decode(data, edge);
        Bitmap bitmap = WebChatTools.sample(data, edge);
        return bitmap == null ? null : new BitmapDrawable(activity.getResources(), bitmap);
    }

    /** Stops the animations and drops everything held in memory. */
    void close() {
        closed = true;
        loader.shutdownNow();
        for (Drawable image : cache.snapshot().values()) if (image instanceof Animatable) ((Animatable) image).stop();
        cache.evictAll();
        bound.clear();
    }

    // Keep references to newer framework classes out of the API 26 path.
    private static final class Animated {
        static Drawable decode(byte[] data, int edge) throws java.io.IOException {
            return ImageDecoder.decodeDrawable(ImageDecoder.createSource(ByteBuffer.wrap(data)), (decoder, info, source) -> {
                int width = info.getSize().getWidth(), height = info.getSize().getHeight();
                if (width > 32768 || height > 32768) throw new IllegalArgumentException();
                int big = Math.max(width, height);
                if (big > edge) decoder.setTargetSampleSize((big + edge - 1) / edge);
            });
        }
    }
}
