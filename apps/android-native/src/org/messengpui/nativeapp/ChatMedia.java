package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.app.Activity;
import android.app.ActivityManager;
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
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewOutlineProvider;
import android.widget.ImageView;
import android.widget.TextView;
import java.io.ByteArrayOutputStream;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import java.util.WeakHashMap;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;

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
    private static final long CELL_AGAIN_MS = 400;
    private static final int ROOM_FOR_ROWS = 6;
    static final int PHOTO_WIDTH_DP = 260, PHOTO_HEIGHT_DP = 320, STICKER_DP = NativeInboxAdapter.STICKER_DP, MIN_SIDE_DP = 56;

    private static final int PLAY_DISC = 0x99000000;
    private static final int PLAY_ARROW = 0xffffffff;
    private static final int WHITE = 0xffffffff;
    private static final int PREVIEW_CACHE_BYTES = 12 * 1024 * 1024;
    private static final int THUMBNAIL_CACHE_BYTES = 2 * 1024 * 1024;
    /** About eighty pictures: a chat list, a group and the way back, without reading any of them twice. */
    private static final int AVATAR_CACHE_BYTES = 12 * 1024 * 1024;

    // ---- rules --------------------------------------------------------------------------------

    /** The kinds that draw a picture inside the bubble list. */
    static boolean hasPreview(int kind) {
        return kind == NativeInbox.KIND_IMAGE || kind == NativeInbox.KIND_STICKER || kind == NativeInbox.KIND_VIDEO;
    }

    /** Only photos and stickers load in full by themselves. A video is never fetched until it is opened. */
    static boolean loadsFull(int kind) {
        return kind == NativeInbox.KIND_IMAGE || kind == NativeInbox.KIND_STICKER;
    }

    /**
     * Whether a larger picture follows the still inside the message. An encrypted video from Messenger holds none
     * and points at one instead, which is fetched like a photo but never in place of the video.
     */
    private static boolean fetches(int kind, long token, boolean still) {
        return loadsFull(kind) || kind == NativeInbox.KIND_VIDEO && token == 0 && !still;
    }

    private byte[] fetch(long handle, NativeInbox.Message row, String key, long token) {
        if (loadsFull(row.kind)) return source.load(handle, row, token);
        byte[] poster = source.poster(handle, row);
        return poster != null ? poster : firstFrame(handle, row, key);
    }

    /**
     * The still of a small GIF that points at none: its own first frame. The file would be read anyway to play in
     * the list, and is kept for that. Any other video without a still keeps its label.
     */
    private byte[] firstFrame(long handle, NativeInbox.Message row, String key) {
        if (!canMove || !source.loop(handle, row) || source.size(handle, row) > ChatMotion.MAX_FILE) return null;
        int era = moving.era();
        byte[] file = source.load(handle, row, 0);
        if (file == null) return null;
        byte[] still = ChatClips.still(file, PREVIEW_EDGE);
        if (still != null && file.length <= ChatMotion.MAX_FILE) moving.put(key, file, era);
        Arrays.fill(file, (byte)0);
        return still;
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
        /** The file it came from can move. */
        final boolean moves;
        Sized(Bitmap bitmap) { this(bitmap, false); }
        Sized(Bitmap bitmap, boolean moves) {
            this.bitmap = bitmap;
            this.moves = moves;
            width = bitmap.getWidth();
            height = bitmap.getHeight();
        }
    }

    private final Activity activity;
    private final Palette palette;
    // Embedded JPEGs do not wait behind a stalled CDN request. No local file or
    // image decode runs during ListView binding, even for a previously unseen row.
    private final ThreadPoolExecutor local = new ThreadPoolExecutor(1, 1, 10, TimeUnit.SECONDS,
            new ArrayBlockingQueue<>(24), new ThreadPoolExecutor.AbortPolicy());
    private final AvatarDisk disk;
    private volatile long appearance;
    /** Of a picture that stands in for one not read yet. */
    private static final long UNCHECKED = -1;
    private static final class Avatar {
        final Bitmap bitmap;
        final long version, saved, appearance;
        Avatar(Bitmap bitmap, long version, long saved, long appearance) {
            this.bitmap = bitmap;
            this.version = version;
            this.saved = saved;
            this.appearance = appearance;
        }
    }
    private final WebChatTools.MediaSource source;
    private final MediaFacts facts;
    private final DataSaver saver;
    /** Attachments the person tapped to load while the network was spared, by thread and message. */
    private final Set<String> asked = new HashSet<>();
    private final ThreadPoolExecutor loader = new ThreadPoolExecutor(2, 2, 10, TimeUnit.SECONDS,
            new ArrayBlockingQueue<>(20), new ThreadPoolExecutor.AbortPolicy());
    /** Pictures of people without a chat, for the row of stories: whatever they take, a chat never waits for them. */
    private final ThreadPoolExecutor strangerLoader = new ThreadPoolExecutor(2, 2, 10, TimeUnit.SECONDS, new LinkedBlockingQueue<>());
    private final Set<String> fetching = ConcurrentHashMap.newKeySet();
    private final android.util.LruCache<String, Sized> thumbnails = new android.util.LruCache<String, Sized>(THUMBNAIL_CACHE_BYTES) {
        @Override protected int sizeOf(String key, Sized value) { return value.bitmap.getAllocationByteCount(); }
    };
    private final android.util.LruCache<String, Sized> previews = new android.util.LruCache<String, Sized>(PREVIEW_CACHE_BYTES) {
        @Override protected int sizeOf(String key, Sized value) { return value.bitmap.getAllocationByteCount(); }
    };
    private final android.util.LruCache<String, Avatar> avatars = new android.util.LruCache<String, Avatar>(AVATAR_CACHE_BYTES) {
        @Override protected int sizeOf(String key, Avatar value) { return value.bitmap.getAllocationByteCount(); }
    };
    // Main thread only.
    private final WeakHashMap<ImageView, String> shown = new WeakHashMap<>();
    private final WeakHashMap<TextView, String> pictures = new WeakHashMap<>();
    private final WeakHashMap<TextView, String> titles = new WeakHashMap<>();
    private final Set<String> loadingPreviews = new HashSet<>();
    private final Set<String> loadingAvatars = new HashSet<>();
    /** Pictures being read for {@link #savedAvatar}; kept apart so a fetch is never held back by a read. */
    private final Set<String> readingSaved = new HashSet<>();
    private final RecentFailures failedAt = new RecentFailures();
    /** Keys on screen now, read by the loader threads so they skip rows already scrolled away. */
    private final Set<String> visible = ConcurrentHashMap.newKeySet();
    private volatile boolean disposed;

    private final Handler main = new Handler(Looper.getMainLooper());
    /** Files of pictures that move, within {@link ChatMotion#KEPT_BYTES}. */
    private final ChatMotion.Files moving = new ChatMotion.Files(ChatMotion.KEPT_BYTES);
    /** Phones short of memory keep stills, as does Android before 9, whose only GIF decoder draws in software. */
    private final boolean canMove;
    private final ChatMotion<ImageView> motion = new ChatMotion<>(new ChatMotion.Host<ImageView>() {
        private final Rect seen = new Rect();
        private final int[] place = new int[2];
        @Override public boolean allowed() { return canMove && !disposed && ValueAnimator.areAnimatorsEnabled(); }
        @Override public int shows(ImageView view) {
            if (!view.isShown() || !view.hasWindowFocus() || !view.getLocalVisibleRect(seen)
                    || seen.height() * 2 <= view.getHeight()) return -1;
            view.getLocationInWindow(place);
            return Math.max(0, place[1] + view.getHeight());
        }
        @Override public boolean work(Runnable task) {
            try { loader.execute(task); }
            catch (RejectedExecutionException full) { return false; }
            return true;
        }
        @Override public void post(Runnable task) { activity.runOnUiThread(task); }
        @Override public void later(Runnable task, long delay) { main.postDelayed(task, delay); }
        @Override public void cancel(Runnable task) { main.removeCallbacks(task); }
    });

    /** A message disappeared, so no decoded picture of it may stay. The caches do not know which was its. */
    private final Runnable forgetPictures = () -> {
        forgetMotion();
        thumbnails.evictAll();
        previews.evictAll();
    };

    private volatile java.util.function.BiFunction<Long, String, byte[]> strangers;

    ChatMedia(Activity activity, String account, WebChatTools.MediaSource source, MediaFacts facts) {
        this.facts = facts;
        this.source = source;
        saver = new DataSaver(activity);
        this.activity = activity;
        palette = Palette.forUiMode(activity.getResources().getConfiguration().uiMode);
        local.allowCoreThreadTimeOut(true);
        ActivityManager memory = (ActivityManager)activity.getSystemService(Context.ACTIVITY_SERVICE);
        canMove = Build.VERSION.SDK_INT >= 28 && memory != null && !memory.isLowRamDevice();
        disk = new AvatarDisk(activity.getCacheDir(), account);
        loader.allowCoreThreadTimeOut(true);
        strangerLoader.allowCoreThreadTimeOut(true);
        MessageExpiry.onRemoved(forgetPictures);
    }

    private int dp(int n) { return Math.round(activity.getResources().getDisplayMetrics().density * n); }

    void dispose() {
        disposed = true;
        MessageExpiry.offRemoved(forgetPictures);
        forgetMotion();
        local.shutdownNow();
        loader.shutdownNow();
        strangerLoader.shutdownNow();
        failedAt.clear();
        shown.clear();
        pictures.clear();
        titles.clear();
        visible.clear();
        thumbnails.evictAll();
        previews.evictAll();
        avatars.evictAll();
    }

    /**
     * Keeps only what a view still holds, which is drawn again as the screen returns. The rest is read from this
     * phone when it is scrolled to. The small stills stay: they stand in until then.
     */
    void away() {
        chatClosed();
        Set<String> held = new HashSet<>(pictures.values());
        held.addAll(titles.values());
        for (String key : avatars.snapshot().keySet()) if (!held.contains(key)) avatars.remove(key);
        moving.keep(visible);
    }

    /** As {@link #away}, of the photos of chats only. */
    void chatClosed() {
        for (String key : previews.snapshot().keySet()) if (!visible.contains(key)) previews.remove(key);
    }

    /** Removes every saved profile picture of the account. Called at sign-out. */
    static void clearAvatars(Context context, String account) {
        AvatarDisk.clear(context.getCacheDir(), account);
    }

    // ---- shared media grid --------------------------------------------------------------------

    /** A square cell that keeps its own size, unlike a chat row. */
    interface Tile {}

    /**
     * A grid cell's thumbnail, from the same caches, workers and limits as chat previews. The full file is never
     * fetched here: a photo without a small version keeps the picture mark. False when the workers are busy,
     * so the caller can bind again shortly.
     */
    <V extends ImageView & Tile> boolean tile(V view, NativeInbox.Message row, long stamp) {
        return bindTile(view, row, stamp);
    }

    private boolean bindTile(ImageView view, NativeInbox.Message row, long stamp) {
        long handle = source.session();
        long token = stamp >>> 6;
        String key = row.threadId + "\n" + row.id + (token == 0 ? "" : "\n" + handle + "/" + token);
        if (!key.equals(shown.get(view))) drop(view);
        if (disposed || row.unsent) return true;
        // A tile's requests and failures are its own: a chat row may still load the full picture.
        String job = key + "\ntile";
        Sized cached = previews.get(key);
        if (cached == null) cached = previews.get(job);
        if (cached == null) cached = thumbnails.get(key);
        view.setTag(key);
        shown.put(view, key);
        visible.add(key);
        view.setForeground(row.kind == NativeInbox.KIND_VIDEO ? playMark(row) : null);
        if (cached != null) {
            view.setImageBitmap(cached.bitmap);
            return true;
        }
        view.setImageDrawable(new PictureMark(palette.muted));
        // A plain attachment's small version comes from the network, so it too waits while that is spared.
        if (handle == 0 || token != 0 && saver.sparing()
                || !retryAllowed(failedAt.get(job), System.currentTimeMillis()) || !loadingPreviews.add(job))
            return true;
        try {
            boolean clip = token == 0 && row.kind == NativeInbox.KIND_VIDEO && !saver.sparing();
            (token == 0 && !clip ? local : loader).execute(() -> {
                Bitmap decoded = null;
                byte[] jpeg = null;
                boolean tried = false;
                try {
                    if (current(handle, key)) {
                        tried = true;
                        jpeg = source.preview(handle, row, token);
                        if (jpeg == null && clip) jpeg = source.poster(handle, row);
                        if (jpeg != null) decoded = WebChatTools.sample(jpeg, THUMBNAIL_EDGE);
                    }
                } catch (RuntimeException | UnsatisfiedLinkError | OutOfMemoryError ignored) {
                } finally { if (jpeg != null) Arrays.fill(jpeg, (byte)0); }
                Bitmap result = decoded;
                boolean asked = tried;
                activity.runOnUiThread(() -> tileLoaded(handle, row, stamp, key, job, asked, result));
            });
        } catch (RejectedExecutionException full) {
            loadingPreviews.remove(job);
            return false;
        }
        return true;
    }

    private void tileLoaded(long handle, NativeInbox.Message row, long stamp, String key, String job, boolean asked,
            Bitmap result) {
        loadingPreviews.remove(job);
        if (!current(handle, key)) return;
        java.util.List<ImageView> cells = new java.util.ArrayList<>();
        for (Map.Entry<ImageView, String> entry : shown.entrySet()) {
            ImageView cell = entry.getKey();
            if (cell instanceof Tile && key.equals(entry.getValue())) cells.add(cell);
        }
        if (!asked) {
            // Skipped while scrolled away, and back since.
            for (ImageView cell : cells) bindTile(cell, row, stamp);
        } else if (result == null) {
            failedAt.put(job, System.currentTimeMillis());
        } else {
            failedAt.remove(job);
            // A plain still is larger than an embedded thumbnail; keep it apart from the chat's full picture.
            if (stamp >>> 6 == 0) thumbnails.put(key, new Sized(result));
            else previews.put(job, new Sized(result));
            for (ImageView cell : cells) cell.setImageBitmap(result);
        }
    }

    // ---- moving pictures ----------------------------------------------------------------------

    /** The list moved or was laid out. */
    void place() { motion.place(); }

    /** The screen is away or covered. */
    void rest() { motion.rest(); }

    /** The chat was left, or a message of it removed. */
    void forgetMotion() {
        motion.clear();
        moving.clear();
    }

    /**
     * Says that this view's message may move: a GIF or animated sticker whose full picture is here, or an
     * encrypted video, which only its saved message says is a GIF. Such a GIF video is the one file read
     * before a press, and only up to {@link ChatMotion#MAX_FILE}.
     */
    private void offer(ImageView view, NativeInbox.Message row, String key, long handle, long token, Sized full) {
        boolean video = row.kind == NativeInbox.KIND_VIDEO && token == 0;
        // A sticker of a plain chat shows a still of its own; only its file says whether it moves.
        boolean unread = plainSticker(row, token) && full == null;
        if (!canMove || handle == 0 || !video && !unread && (full == null || !full.moves)) {
            motion.drop(view);
            return;
        }
        motion.offer(view, key, new ChatMotion.Clip() {
            @Override public int cost() { return video ? ChatMotion.VIDEO_COST : 1; }
            @Override public ChatMotion.Mover prepare() {
            if (disposed || handle != source.session()) return null;
            if (video && (!source.loop(handle, row) || source.size(handle, row) > ChatMotion.MAX_FILE)) return null;
            int era = moving.era();
            byte[] file = moving.get(key);
            if (file == null) {
                file = source.load(handle, row, token);
                if (file == null) return null;
                if (file.length > ChatMotion.MAX_FILE || unread && !ChatMotion.animated(file)) {
                    Arrays.fill(file, (byte)0);
                    return null;
                }
                moving.put(key, file, era);
            }
            // The video's player wipes its copy. An animated picture reads its own for as long as it lives.
            return video ? ChatClips.video(view, file) : ChatClips.picture(view, file);
            }
        });
    }

    private static boolean plainSticker(NativeInbox.Message row, long token) {
        return token != 0 && row.kind == NativeInbox.KIND_STICKER;
    }

    /** Forgets a view that shows something else now, so queued work for it is skipped. */
    void drop(ImageView view) {
        motion.drop(view);
        String old = shown.remove(view);
        if (old != null && !shown.containsValue(old)) visible.remove(old);
    }

    // ---- inline previews ----------------------------------------------------------------------

    /** Bind only a cache hit or a placeholder. An unavailable image uses the ordinary
     * attachment label and open action instead of an empty image-sized rectangle. */
    boolean preview(ImageView view, NativeInbox.Message row, int maxWidthPx, long stamp) {
        if (view instanceof PhotoRuns.Cell) return cell(view, row, maxWidthPx, stamp);
        String old = shown.remove(view);
        if (old != null && !shown.containsValue(old)) visible.remove(old);
        if (disposed || row.unsent || !hasPreview(row.kind)) { release(view); return false; }
        long handle = source.session();
        long token = stamp >>> 6;
        String key = row.threadId + "\n" + row.id + (token == 0 ? "" : "\n" + handle + "/" + token);
        boolean sparing = saver.sparing(), held = sparing && !asked.contains(asking(row));
        motion.keep(view, key);
        // Moving pictures and clips keep still, and are not fetched to move.
        if (sparing) motion.drop(view);
        Sized full = previews.get(key);
        Sized cached = full == null ? thumbnails.get(key) : full;
        if (cached == null && token != 0) cached = thumbnails.get(asking(row));
        long now = System.currentTimeMillis();
        // A picture of a set keeps its place: a tap opens it, where it can be tried again.
        if (!(view instanceof PhotoSetPage.Picture) && !canPreview(row.kind, cached != null, handle, failedAt.get(key), now)) {
            release(view);
            return false;
        }
        view.setTag(key);
        shown.put(view, key);
        visible.add(key);
        // A row bound again while it moves keeps moving: its still and play mark stay away.
        if (!motion.moving(view, key)) {
            style(view, row, cached, maxWidthPx);
            if (cached == null) view.setImageDrawable(new PictureMark(palette.muted));
            else view.setImageBitmap(cached.bitmap);
        }
        if (!sparing && !(view instanceof QuotedPicture) && (cached != null || !plainSticker(row, token))) offer(view, row, key, handle, token, full);
        if (held && full == null && loadsFull(row.kind) && !(view instanceof QuotedPicture)) view.setForeground(new LoadMark());
        if (full == null && handle != 0 && retryAllowed(failedAt.get(key), now)
                && DataSaver.starts(cached != null, token == 0, loadsFull(row.kind), held)
                && loadingPreviews.add(key)) {
            if (cached != null) requestFull(handle, row, key, token);
            else requestThumbnail(handle, row, key, token);
        }
        return true;
    }

    /** A sticker of ours was shown on its way: its saved message shows the same until its own picture is read. */
    void sent(String thread, String id, Drawable picture) {
        String key = thread + "\n" + id;
        if (disposed || thumbnails.get(key) != null) return;
        int width = picture.getIntrinsicWidth(), height = picture.getIntrinsicHeight();
        if (width <= 0 || height <= 0 || width > PREVIEW_EDGE || height > PREVIEW_EDGE) return;
        Bitmap still = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
        Rect before = picture.copyBounds();
        picture.setBounds(0, 0, width, height);
        picture.draw(new Canvas(still));
        picture.setBounds(before);
        thumbnails.put(key, new Sized(still));
    }

    private static String asking(NativeInbox.Message row) { return row.threadId + "\n" + row.id; }

    private boolean held(NativeInbox.Message row) { return saver.sparing() && !asked.contains(asking(row)); }

    /** Whether {@link #preview} left this view's picture for a tap. */
    boolean waits(ImageView view) { return view.getForeground() instanceof LoadMark; }

    /** The person asked for this picture: binding it again fetches it. */
    void loadNow(NativeInbox.Message row) {
        asked.add(asking(row));
        failedAt.keySet().removeIf(key -> key.startsWith(asking(row)));
    }

    boolean sparing() { return saver.sparing(); }

    // ---- tiles of a grid ----------------------------------------------------------------------

    /**
     * One square tile: the embedded still, then the full picture where a row of its own would load it, each
     * decoded for the tile's size and cut to its square. A tile never moves. A picture already held for a row
     * of its own is shown as it is. While the network is spared a tile waits for a tap as a row does.
     */
    private boolean cell(ImageView view, NativeInbox.Message row, int edge, long stamp) {
        drop(view);
        if (disposed || row.unsent || !hasPreview(row.kind)) return false;
        long handle = source.session();
        long token = stamp >>> 6;
        String key = row.threadId + "\n" + row.id + (token == 0 ? "" : "\n" + handle + "/" + token);
        // What a tile asks for and keeps is its own: a row of its own wants a larger picture.
        String job = key + "\ncell" + edge;
        Sized cached = previews.get(key);
        boolean whole = cached != null;
        if (cached == null) cached = previews.get(job);
        whole |= cached != null;
        if (cached == null) cached = thumbnails.get(key);
        if (cached == null) cached = thumbnails.get(job);
        // Ours, as it was on its way.
        if (cached == null && row.whole != null) cached = thumbnails.get(asking(row) + "\n" + row.setIndex);
        view.setTag(job);
        shown.put(view, job);
        visible.add(job);
        boolean held = held(row);
        view.setForeground(row.kind == NativeInbox.KIND_VIDEO ? playMark(row)
                : held && !whole && loadsFull(row.kind) ? new LoadMark() : null);
        if (cached != null) view.setImageBitmap(cached.bitmap);
        else view.setImageDrawable(new PictureMark(palette.muted));
        // A plain attachment has only its preview, as in a row of its own.
        if (whole || !DataSaver.starts(cached != null, token == 0, loadsFull(row.kind), held) || handle == 0
                || !retryAllowed(failedAt.get(job), System.currentTimeMillis()) || !loadingPreviews.add(job))
            return true;
        boolean still = cached == null;
        if (!askCell(token == 0 && still ? local : loader, handle, row, key, job, token, edge, still)) {
            // More tiles than the workers take at once. Asked again shortly, without counting it as a failure.
            view.postDelayed(() -> {
                if (!disposed && job.equals(shown.get(view)) && job.equals(view.getTag()))
                    cell(view, row, edge, stamp);
            }, CELL_AGAIN_MS);
        }
        return true;
    }

    /**
     * Queues one decode of a tile. A screen holds more tiles than rows, so tiles leave room in the queue for
     * rows of their own.
     */
    private boolean askCell(ThreadPoolExecutor workers, long handle, NativeInbox.Message row, String key, String job,
            long token, int edge, boolean still) {
        if (workers.getQueue().remainingCapacity() > ROOM_FOR_ROWS) {
            try {
                workers.execute(() -> fillCell(handle, row, key, job, token, edge, still));
                return true;
            } catch (RejectedExecutionException busy) {
                // Falls through.
            }
        }
        loadingPreviews.remove(job);
        return false;
    }

    /** On a worker. {@code still} asks for the small version first. */
    private void fillCell(long handle, NativeInbox.Message row, String key, String job, long token, int edge,
            boolean still) {
        Bitmap decoded = null;
        byte[] data = null;
        boolean asked = false, full = !still;
        try {
            if (current(handle, job)) {
                asked = true;
                if (still) {
                    data = source.preview(handle, row, token);
                    if (data != null) decoded = square(data, edge, token == 0 ? THUMBNAIL_EDGE : PREVIEW_EDGE);
                }
                // A plain photo whose preview cannot be had is loaded whole, as in a row of its own.
                if (decoded == null && (still ? token != 0 && loadsFull(row.kind) : fetches(row.kind, token, false))) {
                    if (data != null) Arrays.fill(data, (byte)0);
                    full = true;
                    data = fetch(handle, row, key, token);
                    if (data != null) decoded = square(data, edge, PREVIEW_EDGE);
                }
            }
        } catch (RuntimeException | UnsatisfiedLinkError | OutOfMemoryError ignored) {
        } finally { if (data != null) Arrays.fill(data, (byte)0); }
        Bitmap result = decoded;
        boolean tried = asked, wasFull = full;
        activity.runOnUiThread(() -> cellLoaded(handle, row, key, job, token, edge, result, tried, still, wasFull));
    }

    private void cellLoaded(long handle, NativeInbox.Message row, String key, String job, long token, int edge,
            Bitmap result, boolean asked, boolean still, boolean full) {
        loadingPreviews.remove(job);
        if (!current(handle, job)) return;
        java.util.List<ImageView> views = new java.util.ArrayList<>();
        for (Map.Entry<ImageView, String> entry : shown.entrySet())
            if (job.equals(entry.getValue()) && job.equals(entry.getKey().getTag())) views.add(entry.getKey());
        if (result != null) {
            // As in a row: only an embedded still is small enough for the thumbnail cache.
            (full || token != 0 ? previews : thumbnails).put(job, new Sized(result));
            for (ImageView view : views) {
                view.setImageBitmap(result);
                if ((full || token != 0) && waits(view)) view.setForeground(null);
            }
        } else if (asked && (full || !fetches(row.kind, token, false))) {
            failedAt.put(job, System.currentTimeMillis());
            return;
        }
        // What asks the network waits while that is spared; the still came with the message.
        if (held(row) && (asked || !still || token != 0)) return;
        // Now the full photo behind an embedded still, or a request skipped while scrolled away.
        if (still && token == 0 && asked && fetches(row.kind, token, result != null) && loadingPreviews.add(job)) {
            askCell(loader, handle, row, key, job, token, edge, false);
        } else if (!asked && loadingPreviews.add(job)) {
            askCell(loader, handle, row, key, job, token, edge, still);
        }
    }

    /** The middle square of a picture, no larger than the tile nor than a row of its own would decode. */
    private static Bitmap square(byte[] data, int edge, int rowEdge) {
        BitmapFactory.Options options = new BitmapFactory.Options();
        options.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(data, 0, data.length, options);
        if (options.outWidth <= 0 || options.outHeight <= 0 || options.outWidth > 32768 || options.outHeight > 32768)
            return null;
        // The longer side the shared decoder is allowed, so that it picks this very step and turns the picture.
        int sample = PhotoRuns.sample(options.outWidth, options.outHeight, edge, rowEdge);
        Bitmap decoded = WebChatTools.sample(data,
                (Math.max(options.outWidth, options.outHeight) + sample - 1) / sample);
        if (decoded == null) return null;
        int side = Math.min(decoded.getWidth(), decoded.getHeight());
        Bitmap cut = Bitmap.createBitmap(decoded, (decoded.getWidth() - side) / 2,
                (decoded.getHeight() - side) / 2, side, side);
        Bitmap scaled = side > edge ? Bitmap.createScaledBitmap(cut, edge, edge, true) : cut;
        if (cut != decoded && cut != scaled) cut.recycle();
        if (decoded != scaled) decoded.recycle();
        return scaled;
    }

    /**
     * A card's preview picture, at the size its view already has. The view is left hidden when the card has
     * none or it cannot be had. Nothing here asks for an address: the source reads it from the saved card.
     */
    void card(ImageView view, NativeInbox.Message row) {
        drop(view);
        if (disposed || row.unsent || row.card == null || !row.card.picture) { release(view); return; }
        long handle = source.session();
        String key = "card\n" + row.threadId + "\n" + row.id + "\n" + row.card.url;
        Sized cached = previews.get(key);
        // While the network is spared a card goes without its picture: a tap still opens the link. One
        // without a link may get its words with the picture, so it is asked for all the same.
        if (cached == null && (handle == 0 || saver.sparing() && row.card.openable()
                || !retryAllowed(failedAt.get(key), System.currentTimeMillis()))) {
            release(view);
            return;
        }
        view.setTag(key);
        shown.put(view, key);
        visible.add(key);
        view.setVisibility(View.VISIBLE);
        if (cached != null) { view.setImageBitmap(cached.bitmap); return; }
        view.setImageDrawable(new PictureMark(palette.muted));
        if (!loadingPreviews.add(key)) return;
        try {
            loader.execute(() -> {
                Bitmap decoded = null;
                byte[] data = null;
                boolean asked = false;
                try {
                    if (current(handle, key)) {
                        asked = true;
                        data = source.cardPicture(handle, row);
                        if (data != null) decoded = WebChatTools.sample(data, PREVIEW_EDGE);
                    }
                } catch (RuntimeException | UnsatisfiedLinkError | OutOfMemoryError ignored) {
                } finally { if (data != null) Arrays.fill(data, (byte)0); }
                Bitmap result = decoded;
                boolean tried = asked;
                activity.runOnUiThread(() -> cardLoaded(handle, row, key, tried, result));
            });
        } catch (RejectedExecutionException full) {
            loadingPreviews.remove(key);
            view.postDelayed(() -> {
                if (!disposed && key.equals(shown.get(view)) && key.equals(view.getTag())) card(view, row);
            }, CELL_AGAIN_MS);
        }
    }

    private void cardLoaded(long handle, NativeInbox.Message row, String key, boolean asked, Bitmap result) {
        loadingPreviews.remove(key);
        if (!current(handle, key)) return;
        java.util.List<ImageView> views = new java.util.ArrayList<>();
        for (Map.Entry<ImageView, String> entry : shown.entrySet())
            if (key.equals(entry.getValue()) && key.equals(entry.getKey().getTag())) views.add(entry.getKey());
        if (result != null) {
            failedAt.remove(key);
            previews.put(key, new Sized(result));
            for (ImageView view : views) view.setImageBitmap(result);
        } else if (asked) {
            failedAt.put(key, System.currentTimeMillis());
            for (ImageView view : views) { drop(view); release(view); }
        } else {
            // Skipped while scrolled away, and back since.
            for (ImageView view : views) card(view, row);
        }
    }

    private void release(ImageView view) {
        motion.drop(view);
        view.setTag(null);
        view.setImageBitmap(null);
        view.setForeground(null);
        view.setVisibility(View.GONE);
    }

    private boolean current(long handle, String key) {
        return !disposed && visible.contains(key) && handle == source.session();
    }

    private void requestThumbnail(long handle, NativeInbox.Message row, String key, long token) {
        try {
            // CDN stills use the bounded network pool. Keep the embedded
            // thumbnail worker available for scrolling through encrypted media.
            (token == 0 ? local : loader).execute(() -> {
                Bitmap decoded = null;
                byte[] jpeg = null;
                boolean asked = false;
                try {
                    if (current(handle, key)) {
                        asked = true;
                        jpeg = source.preview(handle, row, token);
                        if (jpeg != null) decoded = WebChatTools.sample(jpeg, token == 0 ? THUMBNAIL_EDGE : PREVIEW_EDGE);
                    }
                } catch (RuntimeException | UnsatisfiedLinkError | OutOfMemoryError ignored) {
                } finally { if (jpeg != null) Arrays.fill(jpeg, (byte)0); }
                Bitmap result = decoded;
                boolean tried = asked;
                activity.runOnUiThread(() -> {
                    if (!current(handle, key)) { loadingPreviews.remove(key); return; }
                    // Skipped while scrolled away, and back since.
                    if (!tried) { requestThumbnail(handle, row, key, token); return; }
                    if (result != null) deliverPreview(row, key, result, token != 0);
                    boolean held = held(row);
                    if (fetches(row.kind, token, result != null) && (token == 0 || result == null) && !held)
                        requestFull(handle, row, key, token);
                    // Held for a tap is not a failure, also where no small version came with the message.
                    else finishLoad(handle, row, key, result != null || held);
                });
            });
        } catch (RejectedExecutionException full) {
            shortly(handle, key, () -> requestThumbnail(handle, row, key, token));
        }
    }

    /** The workers have all they take at once. Asked again while still on screen: that is not a failure. */
    private void shortly(long handle, String key, Runnable ask) {
        main.postDelayed(() -> {
            if (current(handle, key)) ask.run();
            else loadingPreviews.remove(key);
        }, CELL_AGAIN_MS);
    }

    private void deliverPreview(NativeInbox.Message row, String key, Bitmap bitmap, boolean full) {
        deliverPreview(row, key, bitmap, full, false);
    }

    private void deliverPreview(NativeInbox.Message row, String key, Bitmap bitmap, boolean full, boolean moves) {
        Sized sized = new Sized(bitmap, moves);
        if (full) previews.put(key, sized);
        else thumbnails.put(key, sized);
        for (Map.Entry<ImageView, String> entry : shown.entrySet()) {
            ImageView view = entry.getKey();
            if (view != null && key.equals(entry.getValue()) && key.equals(view.getTag())) {
                if (!motion.moving(view, key)) {
                    view.setImageBitmap(bitmap);
                    if (!(view instanceof Tile)) {
                        style(view, row, sized, dp(PHOTO_WIDTH_DP));
                        if (!full && loadsFull(row.kind) && held(row) && !(view instanceof QuotedPicture)) view.setForeground(new LoadMark());
                    }
                }
                if ((moves || !full && plainSticker(row, tokenOf(key))) && !(view instanceof Tile) && !(view instanceof QuotedPicture) && !saver.sparing()) {
                    offer(view, row, key, source.session(), tokenOf(key), full ? sized : null);
                    motion.place();
                }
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
                if (view instanceof NativeInboxAdapter.PreviewImage && !(view instanceof PhotoSetPage.Picture)) view.post(() -> {
                    if (current(handle,key) && key.equals(view.getTag()) && previews.get(key) == null
                            && thumbnails.get(key) == null) {
                        ((NativeInboxAdapter.PreviewImage)view).unavailable();
                        release(view);
                        shown.remove(view);
                        if (!shown.containsValue(key)) visible.remove(key);
                    }
                });
            }
        }
    }

    private void style(ImageView view, NativeInbox.Message row, Sized known, int maxWidthPx) {
        int kind = row.kind;
        boolean sticker = kind == NativeInbox.KIND_STICKER;
        int screen = activity.getResources().getDisplayMetrics().widthPixels;
        int maxWidth = sticker ? dp(STICKER_DP) : Math.max(dp(MIN_SIDE_DP), Math.min(Math.min(maxWidthPx, dp(PHOTO_WIDTH_DP)), screen * 7 / 10));
        int maxHeight = sticker ? dp(STICKER_DP) : dp(PHOTO_HEIGHT_DP);
        if (view instanceof QuotedPicture) {
            maxWidth = Math.min(maxWidth, dp(QuotedPicture.WIDTH_DP));
            maxHeight = Math.min(maxHeight, dp(QuotedPicture.HEIGHT_DP));
        }
        int[] size = ScreenParts.box(known == null ? 0 : known.width, known == null ? 0 : known.height, maxWidth, maxHeight,
                dp(MIN_SIDE_DP), defaultSize(kind));
        if (view instanceof PhotoSetPage.Picture)
            size = ((PhotoSetPage.Picture) view).box(known == null ? 0 : known.width, known == null ? 0 : known.height);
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
        view.setForeground(row.kind == NativeInbox.KIND_VIDEO ? playMark(row) : null);
    }

    /** The media token a preview key was made with: 0 for an encrypted attachment. */
    private static long tokenOf(String key) {
        int slash = key.lastIndexOf('/');
        return slash < 0 ? 0 : Long.parseLong(key.substring(slash + 1));
    }

    private void requestFull(long handle, NativeInbox.Message row, String key, long token) {
        try {
            loader.execute(() -> {
                Bitmap decoded = null;
                byte[] data = null;
                boolean moves = false, asked = false;
                int era = moving.era();
                try {
                    if (current(handle, key)) {
                        asked = true;
                        data = fetch(handle, row, key, token);
                        if (data != null) decoded = WebChatTools.sample(data, PREVIEW_EDGE);
                        moves = canMove && decoded != null && data.length <= ChatMotion.MAX_FILE
                                && ChatMotion.animated(data);
                        // Kept now, so that it need not be asked for again to move.
                        if (moves) moving.put(key, data, era);
                    }
                } catch (RuntimeException | UnsatisfiedLinkError | OutOfMemoryError ignored) {
                } finally { if (data != null) Arrays.fill(data, (byte)0); }
                Bitmap result = decoded;
                boolean animated = moves, tried = asked;
                activity.runOnUiThread(() -> {
                    if (!tried && current(handle, key)) { requestFull(handle, row, key, token); return; }
                    if (result != null && current(handle, key)) deliverPreview(row, key, result, true, animated);
                    finishLoad(handle, row, key, result != null);
                });
            });
        } catch (RejectedExecutionException full) {
            shortly(handle, key, () -> requestFull(handle, row, key, token));
        }
    }

    /**
     * Encrypted chats are connected again: what could not be fetched before may be asked for at once. True when
     * there was any, so that its rows are drawn again.
     */
    boolean retryPictures() { return failedAt.keySet().removeIf(id -> !id.startsWith("a:")); }

    // ---- profile pictures ---------------------------------------------------------------------

    /** A new appearance revision causes one worker check per bound thread.
     * Unchanged links can reuse the existing bitmap without disk or network I/O. */
    void invalidateAvatars() {
        ++appearance;
        failedAt.keySet().removeIf(id -> id.startsWith("a:"));
    }

    /** {@code thread} is a conversation, or a person as {@code NativeInboxAdapter.PERSON} and an ID, or null for none. */
    void avatar(TextView view, String thread) {
        if (thread == null) {
            pictures.remove(view);
            return;
        }
        pictures.put(view, thread);
        Avatar saved = avatars.get(thread);
        // Also one that is being checked again: the right one takes its place, never the initial.
        if (saved != null) paintBackground(view, saved.bitmap);
        want(thread, saved);
    }

    /**
     * As {@link #avatar}, but only what this device already holds, however old: nothing is ever fetched. For a
     * screen that must not send a request.
     */
    void savedAvatar(TextView view, String thread) {
        if (thread == null) {
            pictures.remove(view);
            return;
        }
        pictures.put(view, thread);
        Avatar held = avatars.get(thread);
        if (held != null) {
            paintBackground(view, held.bitmap);
            return;
        }
        long handle = source.session();
        if (disposed || !disk.current() || handle == 0 || !readingSaved.add(thread)) return;
        long revision = appearance;
        try {
            loader.execute(() -> {
                try {
                    if (currentAvatar(handle, revision)) {
                        // The version is the session's own record of the picture; reading it asks nothing of the server.
                        AvatarDisk.Entry saved = disk.last(thread);
                        Bitmap bitmap = saved == null ? null : WebChatTools.sample(saved.jpeg, AVATAR_EDGE);
                        if (saved != null) Arrays.fill(saved.jpeg, (byte)0);
                        if (bitmap != null) {
                            try { deliver(thread, round(bitmap), saved.version, saved.saved, handle, revision,
                                    saved.version == source.avatarVersion(handle, thread) ? revision : UNCHECKED); }
                            finally { bitmap.recycle(); }
                        }
                    }
                } catch (RuntimeException | LinkageError | OutOfMemoryError ignored) { }
                activity.runOnUiThread(() -> readingSaved.remove(thread));
            });
        } catch (RejectedExecutionException full) { readingSaved.remove(thread); }
    }

    void headerAvatar(TextView title, String thread) {
        if (thread == null) {
            titles.remove(title);
            title.setCompoundDrawablesRelative(null, null, null, null);
            return;
        }
        titles.put(title, thread);
        Avatar saved = avatars.get(thread);
        // Without one, the view's initial stays.
        if (saved != null) paintTitle(title, saved.bitmap);
        want(thread, saved);
    }

    private boolean currentAvatar(long handle, long revision) {
        return !disposed && disk.current() && revision == appearance && handle == source.session();
    }

    private void want(String thread, Avatar cached) {
        long now = System.currentTimeMillis();
        if (disposed || !disk.current() || loadingAvatars.contains(thread)
                || cached != null && cached.appearance == appearance
                        && !DataSaver.refreshes(saver.sparing(), avatarStale(cached.saved, now))
                || !retryAllowed(failedAt.get("a:" + thread), now)) return;
        long handle = source.session();
        if (handle == 0) return;
        long revision = appearance;
        loadingAvatars.add(thread);
        try {
            loader.execute(() -> {
                boolean loaded = false;
                try {
                    if (currentAvatar(handle, revision)) loaded = loadAvatar(handle, revision, thread, cached);
                } catch (RuntimeException | LinkageError | OutOfMemoryError ignored) { }
                boolean success = loaded;
                activity.runOnUiThread(() -> {
                    loadingAvatars.remove(thread);
                    if (disposed || !disk.current()) return;
                    if (!currentAvatar(handle, revision)) {
                        if (pictures.containsValue(thread) || titles.containsValue(thread)) want(thread, avatars.get(thread));
                    } else if (!success) failedAt.put("a:" + thread, System.currentTimeMillis());
                    else failedAt.remove("a:" + thread);
                });
            });
        } catch (RejectedExecutionException full) { loadingAvatars.remove(thread); }
    }

    private boolean loadAvatar(long handle, long revision, String thread, Avatar cached) {
        long version = source.avatarVersion(handle, thread);
        if (!currentAvatar(handle, revision)) return false;
        if (cached == null) {
            // Links change often, the picture behind them seldom: the last one stands in until this one is here.
            AvatarDisk.Entry last = disk.last(thread);
            if (last != null && last.version != version) {
                Bitmap bitmap;
                try { bitmap = WebChatTools.sample(last.jpeg, AVATAR_EDGE); }
                finally { Arrays.fill(last.jpeg, (byte)0); }
                if (bitmap != null) {
                    try { deliver(thread, round(bitmap), last.version, last.saved, handle, revision, UNCHECKED); }
                    finally { bitmap.recycle(); }
                }
            }
        }
        // Not known to this session, or not yet: what was shown stays.
        if (version == 0) return strangerAvatar(handle, revision, thread, cached);
        long now = System.currentTimeMillis();
        if (cached != null && version == cached.version) {
            deliver(thread, cached.bitmap, version, cached.saved, handle, revision);
            if (!DataSaver.refreshes(saver.sparing(), avatarStale(cached.saved, now))) return true;
        } else {
            AvatarDisk.Entry saved = disk.read(thread, version);
            if (saved != null) {
                Bitmap bitmap;
                try { bitmap = WebChatTools.sample(saved.jpeg, AVATAR_EDGE); }
                finally { Arrays.fill(saved.jpeg, (byte)0); }
                if (bitmap != null) {
                    try { deliver(thread, round(bitmap), version, saved.saved, handle, revision); }
                    finally { bitmap.recycle(); }
                    if (!DataSaver.refreshes(saver.sparing(), avatarStale(saved.saved, now))) return true;
                }
            }
        }
        if (!currentAvatar(handle, revision)) return false;
        byte[] data = source.avatar(handle, thread);
        if (data == null) return false;
        Bitmap square = null;
        try {
            if (!currentAvatar(handle, revision) || version != source.avatarVersion(handle,thread)) return false;
            square = square(data);
            if (square == null) return false;
            deliver(thread, round(square), version, System.currentTimeMillis(), handle, revision);
            ByteArrayOutputStream encoded = new ByteArrayOutputStream();
            if (square.compress(Bitmap.CompressFormat.JPEG, 85, encoded) && currentAvatar(handle, revision)) {
                byte[] jpeg = encoded.toByteArray();
                try {
                    if (currentAvatar(handle, revision) && source.avatarVersion(handle,thread) == version)
                        disk.write(thread, version, jpeg);
                }
                finally { Arrays.fill(jpeg, (byte)0); }
            }
            return true;
        } finally {
            if (square != null) square.recycle();
            Arrays.fill(data, (byte)0);
        }
    }

    /** Finds the picture of a person this session has no chat with, on a worker. */
    void strangers(java.util.function.BiFunction<Long, String, byte[]> value) { strangers = value; }

    /** These people can be looked up now: a picture that could not be had before is tried again. */
    void named(Set<String> people) {
        for (String person : people)
            if (failedAt.remove("a:" + person) != null && pictures.containsValue(person)) want(person, avatars.get(person));
    }

    /** What the picture of a person without a chat is kept as: no version of it is known. */
    private static final long STRANGER = 1;

    /** Kept as any other, and asked for again no sooner. */
    private boolean strangerAvatar(long handle, long revision, String person, Avatar cached) {
        java.util.function.BiFunction<Long, String, byte[]> from = strangers;
        long now = System.currentTimeMillis();
        if (cached != null && cached.version == 0 && !avatarStale(cached.saved, now)) {
            deliver(person, cached.bitmap, 0, cached.saved, handle, revision);
            return true;
        }
        AvatarDisk.Entry kept = disk.read(person, STRANGER);
        if (kept != null) {
            Bitmap bitmap;
            try { bitmap = WebChatTools.sample(kept.jpeg, AVATAR_EDGE); }
            finally { Arrays.fill(kept.jpeg, (byte)0); }
            if (bitmap != null && !avatarStale(kept.saved, now)) {
                try { deliver(person, round(bitmap), 0, kept.saved, handle, revision); }
                finally { bitmap.recycle(); }
                return true;
            }
            if (bitmap != null) bitmap.recycle();
        }
        if (from == null) return false;
        // Not on the workers that a chat's own pictures wait for.
        if (!fetching.add(person)) return true;
        try {
            strangerLoader.execute(() -> {
                boolean loaded = false;
                try { loaded = currentAvatar(handle, revision) && fetchStranger(handle, revision, person, from); }
                catch (RuntimeException | LinkageError | OutOfMemoryError ignored) { }
                finally { fetching.remove(person); }
                if (!loaded) activity.runOnUiThread(() -> failedAt.put("a:" + person, System.currentTimeMillis()));
            });
        } catch (RejectedExecutionException closed) {
            fetching.remove(person);
            return false;
        }
        return true;
    }

    private boolean fetchStranger(long handle, long revision, String person, java.util.function.BiFunction<Long, String, byte[]> from) {
        byte[] data = from.apply(handle, person);
        Bitmap square = data == null ? null : square(data);
        if (square == null) return false;
        try {
            deliver(person, round(square), 0, System.currentTimeMillis(), handle, revision);
            ByteArrayOutputStream encoded = new ByteArrayOutputStream();
            if (square.compress(Bitmap.CompressFormat.JPEG, 85, encoded) && currentAvatar(handle, revision))
                disk.write(person, STRANGER, encoded.toByteArray());
        } finally {
            square.recycle();
            Arrays.fill(data, (byte)0);
        }
        return true;
    }

    private void deliver(String thread, Bitmap bitmap, long version, long saved, long handle, long revision) {
        deliver(thread, bitmap, version, saved, handle, revision, revision);
    }

    /** {@code checked} is the appearance the picture is known to be right for. */
    private void deliver(String thread, Bitmap bitmap, long version, long saved, long handle, long revision, long checked) {
        activity.runOnUiThread(() -> {
            if (!currentAvatar(handle, revision)) return;
            avatars.put(thread, new Avatar(bitmap, version, saved, checked));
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
        int edge = dp(NativeInboxView.FACE_DP);
        drawable.setBounds(0, 0, edge, edge);
        title.setCompoundDrawablePadding(dp(8));
        title.setCompoundDrawablesRelative(drawable, null, null, null);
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

    /** A dark disc with a downward arrow: the picture waits for a tap. */
    private static final class LoadMark extends Drawable {
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path arrow = new Path();
        @Override public void draw(Canvas canvas) {
            Rect b = getBounds();
            float r = Math.min(b.width(), b.height()) / 7f;
            float x = b.exactCenterX(), y = b.exactCenterY();
            paint.setStyle(Paint.Style.FILL);
            paint.setColor(PLAY_DISC);
            canvas.drawCircle(x, y, r, paint);
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(Math.max(2f, r / 9f));
            paint.setStrokeCap(Paint.Cap.ROUND);
            paint.setStrokeJoin(Paint.Join.ROUND);
            paint.setColor(PLAY_ARROW);
            arrow.reset();
            arrow.moveTo(x, y - r * .45f);
            arrow.lineTo(x, y + r * .25f);
            arrow.moveTo(x - r * .32f, y - r * .05f);
            arrow.lineTo(x, y + r * .27f);
            arrow.lineTo(x + r * .32f, y - r * .05f);
            arrow.moveTo(x - r * .4f, y + r * .5f);
            arrow.lineTo(x + r * .4f, y + r * .5f);
            canvas.drawPath(arrow, paint);
        }
        @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); }
        @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
        @Override @SuppressWarnings("deprecation") public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }

    /** The mark of a video, which gets its length once that was read. A GIF has none. */
    private PlayMark playMark(NativeInbox.Message row) {
        PlayMark mark = new PlayMark(dp(1));
        if (row.gif) return mark;
        MediaFacts.Fact fact = facts.of(row, read -> mark.runs(read.seconds));
        if (fact != null) mark.runs(fact.seconds);
        return mark;
    }

    /** A dark disc with a white arrow, drawn over the thumbnail of a video, and its length in the corner. */
    private static final class PlayMark extends Drawable {
        private final float dp;
        private String length = "";

        PlayMark(float dp) { this.dp = dp; }

        void runs(int seconds) {
            length = MediaFacts.length(seconds);
            invalidateSelf();
        }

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
            if (length.isEmpty()) return;
            paint.setTextSize(12 * dp);
            float wide = paint.measureText(length) + 12 * dp, high = 20 * dp, gap = 8 * dp;
            // A small tile keeps only its arrow.
            if (b.width() < wide + 2 * gap || b.height() < 4 * high) return;
            float left = b.right - gap - wide, top = b.bottom - gap - high;
            paint.setColor(PLAY_DISC);
            canvas.drawRoundRect(left, top, left + wide, top + high, high / 2, high / 2, paint);
            paint.setColor(PLAY_ARROW);
            canvas.drawText(length, left + 6 * dp, top + high / 2 - (paint.ascent() + paint.descent()) / 2, paint);
        }

        @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); }
        @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
        @Override @SuppressWarnings("deprecation") public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }
}
