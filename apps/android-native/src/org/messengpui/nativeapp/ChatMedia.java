package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.BitmapShader;
import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.Shader;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.Drawable;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewOutlineProvider;
import android.widget.ImageView;
import android.widget.TextView;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import java.util.WeakHashMap;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.function.LongSupplier;

/**
 * Pictures inside a conversation: inline previews for attachments and profile pictures.
 *
 * <p>Previews start from the JPEG that travels inside a received encrypted attachment, which needs no
 * request. Photos and stickers then load in full, downsampled, into a bounded memory cache. Video and GIF
 * rows keep the thumbnail and a play mark. Plaintext message media never reaches disk. Profile pictures
 * are the one thing kept in app-private cache storage, per account, and are deleted at sign-out.
 *
 * <p>Everything marked "rule" below is pure and host-tested. All sizes and delays are implementation
 * choices, not measurements of Messenger.
 */
final class ChatMedia {
    /** Profile pictures older than this are fetched again, while the old one stays on screen. */
    static final long AVATAR_TTL_MS = 24L * 60 * 60 * 1000;
    /** After a failed request the same picture is not requested again for this long. */
    static final long RETRY_MS = 60_000L;
    /** Stored profile pictures are squares of this edge, in pixels. */
    static final int AVATAR_EDGE = 192;
    /** Largest edge of a decoded preview, in pixels. */
    static final int PREVIEW_EDGE = 720;
    static final int THUMBNAIL_EDGE = 320;
    static final int PHOTO_WIDTH_DP = 260, PHOTO_HEIGHT_DP = 320, STICKER_DP = 120, MIN_SIDE_DP = 56;

    private static final int PLAY_DISC = 0x99000000;
    private static final int PLAY_ARROW = 0xffffffff;
    private static final int WHITE = 0xffffffff;
    private static final int PREVIEW_CACHE_BYTES = 12 * 1024 * 1024;
    private static final int THUMBNAIL_CACHE_BYTES = 2 * 1024 * 1024;
    private static final int AVATAR_CACHE_BYTES = 2 * 1024 * 1024;

    // ---- rules --------------------------------------------------------------------------------

    /** The kinds that draw a picture inside the bubble list. */
    static boolean hasPreview(int kind) {
        return kind == NativeInbox.KIND_IMAGE || kind == NativeInbox.KIND_STICKER || kind == NativeInbox.KIND_VIDEO;
    }

    /** Only photos and stickers load in full by themselves. A video is never fetched until it is opened. */
    static boolean loadsFull(int kind) {
        return kind == NativeInbox.KIND_IMAGE || kind == NativeInbox.KIND_STICKER;
    }

    /** Directory name for one account's profile pictures. Account ids are decimal; anything else is flattened. */
    static String avatarDirectory(String account) {
        StringBuilder name = new StringBuilder("avatars-");
        String id = account == null ? "" : account;
        for (int i = 0; i < id.length() && i < 40; i++) {
            char c = id.charAt(i);
            name.append(c >= '0' && c <= '9' || c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c == '-' ? c : '_');
        }
        return name.toString();
    }

    /** File name of one conversation's picture: the hex SHA-256 of its id, so the id never becomes a path. */
    static String avatarKey(String thread) {
        try {
            byte[] digest = MessageDigest.getInstance("SHA-256").digest(thread.getBytes("UTF-8"));
            StringBuilder hex = new StringBuilder(64);
            for (byte b : digest) {
                hex.append(Character.forDigit((b >> 4) & 15, 16)).append(Character.forDigit(b & 15, 16));
            }
            return hex.toString();
        } catch (java.security.NoSuchAlgorithmException | java.io.UnsupportedEncodingException impossible) {
            throw new IllegalStateException(impossible);
        }
    }

    /** True when a saved picture should be fetched again. A file dated in the future counts as stale. */
    static boolean avatarStale(long modifiedMs, long nowMs) {
        return modifiedMs <= 0 || modifiedMs > nowMs || nowMs - modifiedMs >= AVATAR_TTL_MS;
    }

    /** True when a request that failed at {@code failedAtMs} may be made again; null means it never failed. */
    static boolean retryAllowed(Long failedAtMs, long nowMs) {
        return failedAtMs == null || failedAtMs > nowMs || nowMs - failedAtMs >= RETRY_MS;
    }

    /** Edge-length step for a decoder: the largest power of two that keeps the longer side above {@code edge}. */
    static int sampleSize(int width, int height, int edge) {
        int size = 1;
        while (edge > 0 && Math.max(width, height) / (size * 2) >= edge) size *= 2;
        return size;
    }

    /** What a preview shows before its real size is known. */
    static int[] defaultSize(int kind) {
        return kind == NativeInbox.KIND_STICKER ? new int[]{1, 1} : kind == NativeInbox.KIND_VIDEO ? new int[]{16, 9} : new int[]{4, 3};
    }

    /**
     * The box a picture of {@code width}x{@code height} gets: it fits inside {@code maxWidth}x{@code maxHeight},
     * keeps its aspect ratio, and is never thinner than {@code minSide} (the picture is cropped to fill it).
     * A missing size gives {@code fallback}'s ratio.
     */
    static int[] box(int width, int height, int maxWidth, int maxHeight, int minSide, int[] fallback) {
        if (width <= 0 || height <= 0) { width = fallback[0]; height = fallback[1]; }
        double scale = Math.min((double) maxWidth / width, (double) maxHeight / height);
        int w = (int) Math.round(width * scale), h = (int) Math.round(height * scale);
        return new int[]{Math.min(maxWidth, Math.max(minSide, w)), Math.min(maxHeight, Math.max(minSide, h))};
    }

    /** Negative cache entries must not grow with the entire conversation history. */
    static final class RecentFailures extends LinkedHashMap<String, Long> {
        private static final long serialVersionUID = 1L;
        static final int LIMIT = 512;
        @Override protected boolean removeEldestEntry(Map.Entry<String, Long> entry) { return size() > LIMIT; }
    }

    static boolean canPreview(int kind, boolean cached, long handle, Long lastFailure, long now) {
        return hasPreview(kind) && (cached || handle != 0 && retryAllowed(lastFailure, now));
    }

    // ---- state --------------------------------------------------------------------------------

    private static final class Sized {
        final Bitmap bitmap;
        final int width, height;
        Sized(Bitmap bitmap) { this.bitmap = bitmap; width = bitmap.getWidth(); height = bitmap.getHeight(); }
    }

    private final Activity activity;
    private final Palette palette;
    // Embedded JPEGs do not wait behind a stalled CDN request. No local file or
    // image decode runs during ListView binding, even for a previously unseen row.
    private final ThreadPoolExecutor local = new ThreadPoolExecutor(1, 1, 10, TimeUnit.SECONDS,
            new ArrayBlockingQueue<>(24), new ThreadPoolExecutor.AbortPolicy());
    private final String account;
    private final LongSupplier session;
    private final ThreadPoolExecutor loader = new ThreadPoolExecutor(2, 2, 10, TimeUnit.SECONDS,
            new ArrayBlockingQueue<>(20), new ThreadPoolExecutor.AbortPolicy());
    private final android.util.LruCache<String, Sized> thumbnails = new android.util.LruCache<String, Sized>(THUMBNAIL_CACHE_BYTES) {
        @Override protected int sizeOf(String key, Sized value) { return value.bitmap.getAllocationByteCount(); }
    };
    private final android.util.LruCache<String, Sized> previews = new android.util.LruCache<String, Sized>(PREVIEW_CACHE_BYTES) {
        @Override protected int sizeOf(String key, Sized value) { return value.bitmap.getAllocationByteCount(); }
    };
    private final android.util.LruCache<String, Bitmap> avatars = new android.util.LruCache<String, Bitmap>(AVATAR_CACHE_BYTES) {
        @Override protected int sizeOf(String key, Bitmap value) { return value.getAllocationByteCount(); }
    };
    // Main thread only.
    private final WeakHashMap<ImageView, String> shown = new WeakHashMap<>();
    private final WeakHashMap<TextView, String> pictures = new WeakHashMap<>();
    private final WeakHashMap<TextView, String> titles = new WeakHashMap<>();
    private final Set<String> loadingPreviews = new HashSet<>();
    private final Set<String> loadingAvatars = new HashSet<>();
    private final RecentFailures failedAt = new RecentFailures();
    /** Keys on screen now, read by the loader threads so they skip rows already scrolled away. */
    private final Set<String> visible = ConcurrentHashMap.newKeySet();
    private volatile boolean disposed;

    ChatMedia(Activity activity, String account, LongSupplier session) {
        this.activity = activity;
        palette = Palette.forUiMode(activity.getResources().getConfiguration().uiMode);
        local.allowCoreThreadTimeOut(true);
        this.account = account;
        this.session = session;
        loader.allowCoreThreadTimeOut(true);
    }

    private int dp(int n) { return Math.round(activity.getResources().getDisplayMetrics().density * n); }

    void dispose() {
        disposed = true;
        local.shutdownNow();
        loader.shutdownNow();
        failedAt.clear();
        shown.clear();
        pictures.clear();
        titles.clear();
        visible.clear();
        thumbnails.evictAll();
        previews.evictAll();
        avatars.evictAll();
    }

    /** Removes every saved profile picture of the account. Called at sign-out. */
    static void clearAvatars(Context context, String account) {
        File root = context.getCacheDir();
        if (root == null) return;
        File[] files = new File(root, avatarDirectory(account)).listFiles();
        if (files != null) for (File file : files) file.delete();
        new File(root, avatarDirectory(account)).delete();
    }

    // ---- inline previews ----------------------------------------------------------------------

    /** Bind only a cache hit or a placeholder. An unavailable image uses the ordinary
     * attachment label and open action instead of an empty image-sized rectangle. */
    boolean preview(ImageView view, NativeInbox.Message row, int maxWidthPx) {
        String old = shown.remove(view);
        if (old != null && !shown.containsValue(old)) visible.remove(old);
        if (disposed || row.unsent || !hasPreview(row.kind)) { release(view); return false; }
        String key = row.threadId + "\n" + row.id;
        long handle = session.getAsLong();
        Sized full = previews.get(key);
        Sized cached = full == null ? thumbnails.get(key) : full;
        long now = System.currentTimeMillis();
        if (!canPreview(row.kind, cached != null, handle, failedAt.get(key), now)) {
            release(view);
            return false;
        }
        view.setTag(key);
        shown.put(view, key);
        visible.add(key);
        style(view, row.kind, cached, maxWidthPx);
        if (cached == null) view.setImageDrawable(new PictureMark(palette.muted));
        else view.setImageBitmap(cached.bitmap);
        if (full == null && handle != 0 && retryAllowed(failedAt.get(key), now)
                && (cached == null || loadsFull(row.kind)) && loadingPreviews.add(key)) {
            if (cached != null) requestFull(handle, row, key);
            else requestThumbnail(handle, row, key);
        }
        return true;
    }

    private void release(ImageView view) {
        view.setTag(null);
        view.setImageBitmap(null);
        view.setForeground(null);
        view.setVisibility(View.GONE);
    }

    private boolean current(long handle, String key) {
        return !disposed && visible.contains(key) && handle == session.getAsLong();
    }

    private void requestThumbnail(long handle, NativeInbox.Message row, String key) {
        try {
            local.execute(() -> {
                Bitmap decoded = null;
                byte[] jpeg = null;
                try {
                    if (current(handle, key)) {
                        jpeg = NativeWebSession.thumbnailNative(handle, row.threadId, row.id);
                        if (jpeg != null) decoded = WebChatTools.sample(jpeg, THUMBNAIL_EDGE);
                    }
                } catch (RuntimeException | UnsatisfiedLinkError | OutOfMemoryError ignored) {
                } finally { if (jpeg != null) Arrays.fill(jpeg, (byte)0); }
                Bitmap result = decoded;
                activity.runOnUiThread(() -> {
                    if (!current(handle, key)) { loadingPreviews.remove(key); return; }
                    if (result != null) deliverPreview(row, key, result, false);
                    if (loadsFull(row.kind)) requestFull(handle, row, key);
                    else finishLoad(handle, row, key, result != null);
                });
            });
        } catch (RejectedExecutionException full) { finishLoad(handle, row, key, false); }
    }

    private void deliverPreview(NativeInbox.Message row, String key, Bitmap bitmap, boolean full) {
        Sized sized = new Sized(bitmap);
        if (full) previews.put(key, sized);
        else thumbnails.put(key, sized);
        for (Map.Entry<ImageView, String> entry : shown.entrySet()) {
            ImageView view = entry.getKey();
            if (view != null && key.equals(entry.getValue()) && key.equals(view.getTag())) {
                view.setImageBitmap(bitmap);
                style(view, row.kind, sized, dp(PHOTO_WIDTH_DP));
            }
        }
    }

    private void finishLoad(long handle, NativeInbox.Message row, String key, boolean success) {
        loadingPreviews.remove(key);
        if (!current(handle, key)) return;
        if (success) { failedAt.remove(key); return; }
        failedAt.put(key, System.currentTimeMillis());
        if (thumbnails.get(key) != null) return;
        for (Map.Entry<ImageView, String> entry : shown.entrySet()) {
            ImageView view = entry.getKey();
            if (view != null && key.equals(entry.getValue()) && key.equals(view.getTag())) {
                view.setContentDescription("Preview unavailable. Tap to open attachment");
                view.setBackgroundColor(palette.surface);
                view.setImageDrawable(new PictureMark(palette.muted));
            }
        }
    }

    private void style(ImageView view, int kind, Sized known, int maxWidthPx) {
        boolean sticker = kind == NativeInbox.KIND_STICKER;
        int screen = activity.getResources().getDisplayMetrics().widthPixels;
        int maxWidth = sticker ? dp(STICKER_DP) : Math.max(dp(MIN_SIDE_DP), Math.min(Math.min(maxWidthPx, dp(PHOTO_WIDTH_DP)), screen * 7 / 10));
        int maxHeight = sticker ? dp(STICKER_DP) : dp(PHOTO_HEIGHT_DP);
        int[] size = box(known == null ? 0 : known.width, known == null ? 0 : known.height, maxWidth, maxHeight,
                dp(MIN_SIDE_DP), defaultSize(kind));
        ViewGroup.LayoutParams params = view.getLayoutParams();
        if (params != null && (params.width != size[0] || params.height != size[1])) {
            params.width = size[0];
            params.height = size[1];
            view.setLayoutParams(params);
        }
        view.setVisibility(View.VISIBLE);
        view.setScaleType(known == null ? ImageView.ScaleType.FIT_CENTER : ImageView.ScaleType.CENTER_CROP);
        view.setBackgroundColor(sticker && known != null ? 0 : palette.surface);
        final int radius = dp(14);
        view.setOutlineProvider(new ViewOutlineProvider() {
            @Override public void getOutline(View v, android.graphics.Outline outline) {
                outline.setRoundRect(0, 0, v.getWidth(), v.getHeight(), radius);
            }
        });
        view.setClipToOutline(!sticker);
        view.setForeground(kind == NativeInbox.KIND_VIDEO ? new PlayMark() : null);
    }

    private void requestFull(long handle, NativeInbox.Message row, String key) {
        try {
            loader.execute(() -> {
                Bitmap decoded = null;
                byte[] data = null;
                try {
                    if (current(handle, key)) {
                        data = NativeWebSession.mediaNative(handle, row.threadId, row.id);
                        if (data != null) decoded = WebChatTools.sample(data, PREVIEW_EDGE);
                    }
                } catch (RuntimeException | UnsatisfiedLinkError | OutOfMemoryError ignored) {
                } finally { if (data != null) Arrays.fill(data, (byte)0); }
                Bitmap result = decoded;
                activity.runOnUiThread(() -> {
                    if (result != null && current(handle, key)) deliverPreview(row, key, result, true);
                    finishLoad(handle, row, key, result != null);
                });
            });
        } catch (RejectedExecutionException full) { finishLoad(handle, row, key, false); }
    }

    // ---- profile pictures ---------------------------------------------------------------------

    /** Binds a round conversation picture to {@code view}. The caller has already drawn the initial. */
    void avatar(TextView view, String thread) {
        pictures.put(view, thread);
        Bitmap saved = avatars.get(thread);
        if (saved != null) { paintBackground(view, saved); return; }
        want(thread);
    }

    /** Shows the picture of the conversation next to its title, or nothing when {@code thread} is null. */
    void headerAvatar(TextView title, String thread) {
        if (thread == null) {
            titles.remove(title);
            title.setCompoundDrawablesRelative(null, null, null, null);
            return;
        }
        titles.put(title, thread);
        Bitmap saved = avatars.get(thread);
        if (saved != null) paintTitle(title, saved);
        else {
            title.setCompoundDrawablesRelative(null, null, null, null);
            want(thread);
        }
    }

    private void want(String thread) {
        if (disposed || loadingAvatars.contains(thread) || !retryAllowed(failedAt.get("a:" + thread), System.currentTimeMillis())) return;
        loadingAvatars.add(thread);
        long handle = session.getAsLong();
        try {
            loader.execute(() -> {
                Bitmap result = null;
                boolean failed = false;
                try {
                    File file = file(thread);
                    Bitmap saved = file == null ? null : readSaved(file);
                    boolean fresh = saved != null && !avatarStale(file.lastModified(), System.currentTimeMillis());
                    if (saved != null) {
                        result = round(saved);
                        deliver(thread, result);
                    }
                    if (!fresh && handle != 0 && !disposed && handle == session.getAsLong()) {
                        byte[] data = NativeWebSession.mediaNative(handle, thread, null);
                        Bitmap square = data == null ? null : square(data);
                        if (square != null) {
                            if (file != null) write(file, square);
                            result = round(square);
                            deliver(thread, result);
                        } else failed = true;
                    }
                } catch (RuntimeException | OutOfMemoryError ignored) { failed = true; }
                boolean missed = failed;
                activity.runOnUiThread(() -> {
                    loadingAvatars.remove(thread);
                    if (missed) failedAt.put("a:" + thread, System.currentTimeMillis());
                });
            });
        } catch (RejectedExecutionException full) { loadingAvatars.remove(thread); }
    }

    private void deliver(String thread, Bitmap bitmap) {
        activity.runOnUiThread(() -> {
            if (disposed) return;
            avatars.put(thread, bitmap);
            for (Map.Entry<TextView, String> entry : pictures.entrySet()) {
                if (thread.equals(entry.getValue())) paintBackground(entry.getKey(), bitmap);
            }
            for (Map.Entry<TextView, String> entry : titles.entrySet()) {
                if (thread.equals(entry.getValue())) paintTitle(entry.getKey(), bitmap);
            }
        });
    }

    private void paintBackground(TextView view, Bitmap image) {
        view.setText("");
        view.setBackground(new BitmapDrawable(activity.getResources(), image));
    }

    private void paintTitle(TextView title, Bitmap image) {
        BitmapDrawable drawable = new BitmapDrawable(activity.getResources(), image);
        int edge = dp(32);
        drawable.setBounds(0, 0, edge, edge);
        title.setCompoundDrawablePadding(dp(10));
        title.setCompoundDrawablesRelative(drawable, null, null, null);
    }

    private File file(String thread) {
        File root = activity.getCacheDir();
        if (root == null) return null;
        File directory = new File(root, avatarDirectory(account));
        if (!directory.isDirectory() && !directory.mkdirs() && !directory.isDirectory()) return null;
        return new File(directory, avatarKey(thread));
    }

    private static Bitmap readSaved(File file) {
        if (!file.isFile() || file.length() <= 0 || file.length() > 256 * 1024) return null;
        return BitmapFactory.decodeFile(file.getPath());
    }

    private static void write(File file, Bitmap square) {
        File temporary = new File(file.getPath() + ".tmp");
        try (FileOutputStream out = new FileOutputStream(temporary)) {
            if (!square.compress(Bitmap.CompressFormat.JPEG, 85, out)) throw new IOException();
        } catch (IOException failed) { temporary.delete(); return; }
        if (!temporary.renameTo(file)) temporary.delete();
    }

    /** The centre of the picture as an opaque square, ready to store. */
    private static Bitmap square(byte[] data) {
        Bitmap raw = WebChatTools.sample(data, AVATAR_EDGE * 2);
        if (raw == null) return null;
        Bitmap out = Bitmap.createBitmap(AVATAR_EDGE, AVATAR_EDGE, Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(out);
        canvas.drawColor(WHITE);
        float scale = (float) AVATAR_EDGE / Math.min(raw.getWidth(), raw.getHeight());
        Matrix transform = new Matrix();
        transform.setScale(scale, scale);
        transform.postTranslate((AVATAR_EDGE - raw.getWidth() * scale) / 2, (AVATAR_EDGE - raw.getHeight() * scale) / 2);
        canvas.drawBitmap(raw, transform, new Paint(Paint.FILTER_BITMAP_FLAG));
        raw.recycle();
        return out;
    }

    private Bitmap round(Bitmap square) {
        int size = Math.min(AVATAR_EDGE, dp(56));
        Bitmap out = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888);
        Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
        BitmapShader shader = new BitmapShader(square, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP);
        Matrix transform = new Matrix();
        float scale = (float) size / Math.min(square.getWidth(), square.getHeight());
        transform.setScale(scale, scale);
        shader.setLocalMatrix(transform);
        paint.setShader(shader);
        new Canvas(out).drawCircle(size / 2f, size / 2f, size / 2f, paint);
        return out;
    }

    /** A neutral picture glyph while a preview is pending or unavailable. */
    private static final class PictureMark extends Drawable {
        final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        final Path hills = new Path();
        PictureMark(int color) { paint.setColor(color); }
        @Override public void draw(Canvas canvas) {
            Rect b = getBounds();
            float r = Math.min(b.width(),b.height()) / 9f;
            float x = b.exactCenterX(), y = b.exactCenterY();
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(Math.max(2f, r / 10f));
            paint.setStrokeJoin(Paint.Join.ROUND);
            canvas.drawRoundRect(x-r, y-r*.8f, x+r, y+r*.8f, r*.18f, r*.18f, paint);
            hills.reset();
            hills.moveTo(x-r*.95f,y+r*.52f);
            hills.lineTo(x-r*.49f,y+r*.04f);
            hills.lineTo(x-r*.19f,y+r*.32f);
            hills.lineTo(x+r*.35f,y-r*.21f);
            hills.lineTo(x+r*.95f,y+r*.38f);
            canvas.drawPath(hills, paint);
            paint.setStyle(Paint.Style.FILL);
            canvas.drawCircle(x-r*.45f, y-r*.34f, r*.14f, paint);
        }
        @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); }
        @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
        @Override @SuppressWarnings("deprecation") public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }

    /** A dark disc with a white arrow, drawn over the thumbnail of a video. */
    private static final class PlayMark extends Drawable {
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path arrow = new Path();

        @Override public void draw(Canvas canvas) {
            Rect b = getBounds();
            float r = Math.min(b.width(), b.height()) * 0.18f;
            float cx = b.exactCenterX(), cy = b.exactCenterY();
            paint.setColor(PLAY_DISC);
            canvas.drawCircle(cx, cy, r, paint);
            arrow.reset();
            arrow.moveTo(cx - r * 0.3f, cy - r * 0.5f);
            arrow.lineTo(cx - r * 0.3f, cy + r * 0.5f);
            arrow.lineTo(cx + r * 0.55f, cy);
            arrow.close();
            paint.setColor(PLAY_ARROW);
            canvas.drawPath(arrow, paint);
        }

        @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); }
        @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
        @Override @SuppressWarnings("deprecation") public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }
}
