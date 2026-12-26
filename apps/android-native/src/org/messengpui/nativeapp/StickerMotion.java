package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.app.Activity;
import android.app.ActivityManager;
import android.content.Context;
import android.graphics.Rect;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.view.View;
import android.widget.AbsListView;
import android.widget.ImageView;
import java.util.Arrays;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.function.Supplier;

/**
 * Moves the stickers of a grid or a row, by the rules of {@link ChatMotion}: those in view, once the list has come
 * to rest, and never where the phone's animations are off. Each keeps its still until its frames are ready.
 */
final class StickerMotion {
    /** A panel shows about fifteen, a tall one with half rows about twenty. */
    static final int LIMIT = 20;

    private final Activity activity;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ThreadPoolExecutor worker = new ThreadPoolExecutor(3, 3, 5, TimeUnit.SECONDS,
            new ArrayBlockingQueue<>(LIMIT * 2), new ThreadPoolExecutor.AbortPolicy());
    private final ChatMotion.Files files = new ChatMotion.Files(ChatMotion.KEPT_BYTES);
    private final boolean able;
    private volatile boolean closed;

    private final ChatMotion<ImageView> motion = new ChatMotion<>(new ChatMotion.Host<ImageView>() {
        private final Rect seen = new Rect();
        private final int[] place = new int[2];
        @Override public boolean allowed() { return able && !closed && ValueAnimator.areAnimatorsEnabled(); }
        @Override public int shows(ImageView view) {
            if (!view.isShown() || !view.getGlobalVisibleRect(seen)
                    || seen.height() * 2 <= view.getHeight() || seen.width() * 2 <= view.getWidth()) return -1;
            // The first of them come first.
            view.getLocationInWindow(place);
            return Integer.MAX_VALUE / 2 - place[1] * 8 - place[0];
        }
        @Override public boolean work(Runnable task) {
            try { worker.execute(task); }
            catch (RejectedExecutionException full) { return false; }
            return true;
        }
        @Override public void post(Runnable task) { activity.runOnUiThread(task); }
        @Override public void later(Runnable task, long delay) { main.postDelayed(task, delay); }
        @Override public void cancel(Runnable task) { main.removeCallbacks(task); }
    }, LIMIT);

    StickerMotion(Activity activity) {
        this.activity = activity;
        worker.allowCoreThreadTimeOut(true);
        ActivityManager memory = (ActivityManager) activity.getSystemService(Context.ACTIVITY_SERVICE);
        able = Build.VERSION.SDK_INT >= 28 && memory != null && !memory.isLowRamDevice();
    }

    /**
     * {@code cell} shows the still of the sticker {@code key} now. {@code read}, on a worker, gives its file, which
     * is wiped once used, or null.
     */
    void offer(ImageView cell, String key, Supplier<byte[]> read) {
        if (!able || closed) return;
        motion.offer(cell, key, () -> {
            if (closed) return null;
            int era = files.era();
            byte[] file = files.get(key);
            if (file == null) {
                file = read.get();
                if (file == null) return null;
                if (file.length > ChatMotion.MAX_FILE || !ChatMotion.animated(file)) {
                    Arrays.fill(file, (byte) 0);
                    return null;
                }
                files.put(key, file, era);
            }
            return ChatClips.picture(cell, file, Math.max(1, cell.getHeight() - cell.getPaddingTop() - cell.getPaddingBottom()));
        });
        main.removeCallbacks(placing);
        main.post(placing);
    }

    private final Runnable placing = motion::place;

    /** Whether this cell shows this sticker moving, so that its still must not be put back. */
    boolean moving(ImageView cell, String key) { return motion.moving(cell, key); }

    /** Before {@code cell} is given the still of {@code key}: another sticker's motion in it ends. */
    void keep(ImageView cell, String key) { motion.keep(cell, key); }

    /** Worker only. The file of a sticker that was read for its still, so that it is not read again to move. */
    void know(String key, byte[] file) {
        if (able && !closed && file.length <= ChatMotion.MAX_FILE && ChatMotion.animated(file)) files.put(key, file, files.era());
    }

    /** The cell shows something else, or nothing. */
    void drop(ImageView cell) { motion.drop(cell); }

    void place() { if (!closed) motion.place(); }

    /** Follows a list as it is moved or shown again. Another listener of its scrolling calls {@link #place} itself. */
    void follow(View scroller) {
        scroller.addOnLayoutChangeListener((view, l, t, r, b, ol, ot, or, ob) -> place());
        if (scroller instanceof AbsListView) ((AbsListView) scroller).setRecyclerListener(cell -> {
            if (cell instanceof ImageView) drop((ImageView) cell);
        });
    }

    void close() {
        closed = true;
        worker.shutdownNow();
        motion.clear();
        files.clear();
    }
}
