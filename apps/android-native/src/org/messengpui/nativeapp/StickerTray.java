package org.messengpui.nativeapp;

import android.app.Activity;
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
        byte[] read(long session, StickerRecents.Entry entry);
        /** Main thread. The caller owns the prepared preview and clears the upload bytes. */
        void picked(StickerRecents.Entry entry, Selection selection);
        void note(String text);
        /** Whether pictures wait for a tap, to spare the network. */
        default boolean sparing() { return false; }
    }

    private static final int EDGE_DP = 84;
    private final Activity activity;
    private final Palette palette;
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
    /** Held back by Data saver, then tapped: these are fetched. */
    private final java.util.Set<String> tapped = new java.util.HashSet<>();
    private final java.util.Map<ImageView,String> bound = new java.util.WeakHashMap<>();
    private volatile boolean closed;
    /** Told of each sticker whose picture could not be read. */
    private java.util.function.Consumer<StickerRecents.Entry> unavailable = entry -> { };

    StickerTray(Activity activity, Palette palette, Host host) {
        this.activity = activity;
        this.palette = palette;
        this.host = host;
        loader.allowCoreThreadTimeOut(true);
        selection.allowCoreThreadTimeOut(true);
    }

    private int dp(int n) { return Math.round(activity.getResources().getDisplayMetrics().density * n); }
    private static String key(StickerRecents.Entry e) { return e.thread + "\n" + e.id; }

    /** Show saved references first on the favorites tab and newest items in
     * Recent. Only the selected tab is bound to the grid. */
    View content(java.util.Map<StickerRecents.Entry,Long> eligible, StickerRecents favorites) {
        if (eligible.isEmpty()) {
            android.widget.TextView none = new android.widget.TextView(activity);
            none.setPadding(dp(18), dp(12), dp(18), dp(12));
            none.setGravity(android.view.Gravity.CENTER);
            none.setTextColor(palette.muted);
            none.setText(host.catalogOnly() ? "Recent Messenger stickers from chats without end-to-end encryption appear here."
                    : "Stickers you send or receive appear here.");
            return none;
        }
        final List<StickerRecents.Entry> entries = new ArrayList<>();
        android.widget.LinearLayout column = new android.widget.LinearLayout(activity);
        column.setOrientation(android.widget.LinearLayout.VERTICAL);
        android.widget.LinearLayout tabs = new android.widget.LinearLayout(activity);
        android.widget.Button recent = new android.widget.Button(activity), pinned = new android.widget.Button(activity);
        recent.setText("Recent");
        pinned.setText("Favorites");
        for (android.widget.Button tab : new android.widget.Button[]{recent, pinned}) {
            tab.setAllCaps(false);
            tab.setStateListAnimator(null);
        }
        tabs.addView(recent, new android.widget.LinearLayout.LayoutParams(0, dp(48),1));
        tabs.addView(pinned, new android.widget.LinearLayout.LayoutParams(0, dp(48),1));
        column.addView(tabs);
        android.widget.TextView hint = new android.widget.TextView(activity);
        hint.setPadding(dp(18), dp(6), dp(18), dp(6));
        hint.setTextColor(palette.muted);
        hint.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        column.addView(hint);
        GridView grid = new GridView(activity);
        grid.setColumnWidth(dp(EDGE_DP));
        grid.setNumColumns(GridView.AUTO_FIT);
        grid.setStretchMode(GridView.STRETCH_COLUMN_WIDTH);
        grid.setPadding(dp(8), dp(8), dp(8), dp(8));
        column.addView(grid,new android.widget.LinearLayout.LayoutParams(-1,0,1));
        BaseAdapter adapter = new BaseAdapter() {
            public int getCount() { return entries.size(); }
            public Object getItem(int i) { return entries.get(i); }
            public long getItemId(int i) { return i; }
            public View getView(int i, View recycled, ViewGroup parent) {
                ImageView cell = (ImageView) recycled;
                if (cell == null) {
                    // Keep one set of params per cell. GridView marks the cell it measured with through them;
                    // new params on reuse leave cell 0 unattached, without accessibility or animation.
                    cell = new ImageView(activity);
                    cell.setLayoutParams(new GridView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(EDGE_DP)));
                }
                cell.setScaleType(ImageView.ScaleType.FIT_CENTER);
                cell.setPadding(dp(4), dp(4), dp(4), dp(4));
                StickerRecents.Entry item = entries.get(i);
                boolean saved = favorites.contains(item);
                cell.setContentDescription("Sticker " + (i + 1) + (saved ? ". Favorite. Hold to remove" : ". Hold to favorite"));
                cell.setForeground(saved ? new Star() : null);
                bind(cell,item);
                return cell;
            }
        };
        grid.setAdapter(adapter);
        final boolean[] favoritesOnly = {false};
        Runnable display = () -> {
            if (closed) return;
            for (ImageView cell : bound.keySet()) if (cell != null) {
                stop(cell.getDrawable());
                cell.setImageDrawable(null);
            }
            visible.clear();
            bound.clear();
            entries.clear();
            entries.addAll(favorites.tab(eligible, favoritesOnly[0]));
            recent.setEnabled(favoritesOnly[0]);
            pinned.setEnabled(!favoritesOnly[0]);
            for (android.widget.Button tab : new android.widget.Button[]{recent, pinned}) {
                // The tab on show is the disabled one.
                tab.setTextColor(tab.isEnabled() ? palette.muted : palette.ink);
                tab.setBackgroundColor(tab.isEnabled() ? 0 : palette.surface);
            }
            hint.setText(entries.isEmpty() ? "Hold a recent sticker to add it to Favorites."
                    : favoritesOnly[0] ? "Hold a sticker to remove it from Favorites." : "Hold a sticker to add or remove a favorite.");
            adapter.notifyDataSetChanged();
            grid.setSelection(0);
        };
        // A recent sticker whose picture is no longer to be had cannot be sent either. A favorite stays, and says so.
        unavailable = entry -> {
            if (!favoritesOnly[0] && !favorites.contains(entry) && entries.remove(entry)) adapter.notifyDataSetChanged();
        };
        recent.setOnClickListener(v -> { if (!choosing) { favoritesOnly[0]=false; display.run(); } });
        pinned.setOnClickListener(v -> { if (!choosing) { favoritesOnly[0]=true; display.run(); } });
        grid.setOnItemClickListener((parent, view, index, id) -> {
            if (closed || index<0 || index>=entries.size() || !key(entries.get(index)).equals(bound.get(view))) return;
            if (held(key(entries.get(index)))) {
                // The first tap only shows the picture; choosing it takes another.
                tapped.add(key(entries.get(index)));
                adapter.notifyDataSetChanged();
            } else choose(entries.get(index));
        });
        grid.setOnItemLongClickListener((parent, view, index, id) -> {
            if (closed || choosing || host.handle() == 0 || index<0 || index>=entries.size()) return true;
            StickerRecents.Entry item = entries.get(index);
            if (!key(item).equals(bound.get(view))) return true;
            boolean remove = favorites.contains(item);
            boolean changed = remove ? favorites.remove(item) : favorites.record(item.thread,item.id,System.currentTimeMillis());
            if (changed) {
                host.note(remove ? "Removed from Favorites" : "Added to Favorites");
                if (favoritesOnly[0]) display.run();
                else adapter.notifyDataSetChanged();
            } else host.note("Can’t change this favorite");
            return true;
        });
        display.run();
        return column;
    }

    private final class Star extends Drawable {
        private final android.graphics.Paint paint = new android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG);
        @Override public void draw(android.graphics.Canvas canvas) {
            android.graphics.Rect box=getBounds();
            float x=box.right-dp(13), y=box.top+dp(13);
            paint.setColor(0xff303342);
            canvas.drawCircle(x,y,dp(11),paint);
            paint.setColor(0xffffda58);
            paint.setTextAlign(android.graphics.Paint.Align.CENTER);
            paint.setTextSize(dp(16));
            canvas.drawText("★",x,y+dp(5),paint);
        }
        @Override public void setAlpha(int value) { paint.setAlpha(value); }
        @Override public void setColorFilter(android.graphics.ColorFilter value) { paint.setColorFilter(value); }
        @Override public int getOpacity() { return android.graphics.PixelFormat.TRANSLUCENT; }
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
        if (held(key)) {
            cell.setImageDrawable(new LoadMark(palette.muted, dp(12)));
            cell.setContentDescription(cell.getContentDescription() + ". " + LoadMark.WORDS);
            return;
        }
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
                        data = host.read(session, entry);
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
                    if (result == null && active == null) unavailable.accept(entry);
                });
            });
        } catch (RejectedExecutionException full) { loading.remove(key); }
    }

    private boolean held(String key) {
        return StickerList.waits(host.sparing(), cache.get(key) != null, tapped.contains(key));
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

    /** Worker only. A sticker of a pack or a search, as WebP, or null when its picture cannot be used. */
    static Selection listed(android.content.res.Resources resources, byte[] data) {
        if (data == null) return null;
        Bitmap shown = WebChatTools.sample(data, 480);
        if (shown == null) return null;
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(data, 0, data.length, bounds);
        int width = bounds.outWidth, height = bounds.outHeight;
        if (!isWebp(data)) {
            java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
            if (!shown.compress(webp(), 100, out)) return null;
            data = out.toByteArray();
            width = shown.getWidth();
            height = shown.getHeight();
        }
        return validDimensions(width, height) ? new Selection(data, new BitmapDrawable(resources, shown), width, height) : null;
    }

    /** Without loss from Android 11; the older form at its best before that. Both keep the clear ground. */
    @SuppressWarnings("deprecation")
    private static Bitmap.CompressFormat webp() {
        return Build.VERSION.SDK_INT >= 30 ? Bitmap.CompressFormat.WEBP_LOSSLESS : Bitmap.CompressFormat.WEBP;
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
                    if (!closed && session == host.handle()) data = host.read(session, entry);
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
