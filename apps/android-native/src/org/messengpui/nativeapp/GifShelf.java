package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.drawable.AnimatedImageDrawable;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.ImageDecoder;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import android.util.LruCache;
import android.view.Gravity;
import android.view.View;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.HashSet;
import java.util.Set;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;

/**
 * GIPHY's GIFs in the panel, a wall of moving previews and the moods to choose from, and those of a search. Looking only reads, and
 * each request is made by opening the page or a mood. Previews are held in memory only; with the network spared
 * they wait for a tap and then show a still frame, as stickers do. Choosing a GIF hands it to the host.
 */
final class GifShelf {
    interface Host {
        /** The running session for this account, or 0. */
        long handle();
        /** A GIF whose preview is on show was tapped. */
        void chosen(long gif);
    }

    /** Previews are decoded no larger than this on a side. */
    private static final int EDGE_PX = 400;
    private static final int CACHE_BYTES = 8 * 1024 * 1024;
    private static final int MOVING_CELLS = 40;

    private final Activity activity;
    private final Palette palette;
    private final Host host;
    private final DataSaver saver;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService reads = Executors.newSingleThreadExecutor();
    private final ThreadPoolExecutor pictures = new ThreadPoolExecutor(2, 2, 5, TimeUnit.SECONDS,
            new ArrayBlockingQueue<>(48), new ThreadPoolExecutor.AbortPolicy());
    private final LruCache<Long, byte[]> files = new LruCache<Long, byte[]>(CACHE_BYTES) {
        @Override protected int sizeOf(Long key, byte[] value) { return value.length; }
    };
    private final LruCache<Long, Drawable> shown = new LruCache<>(MOVING_CELLS);
    /** Tapped while previews were held back, being fetched, and fetched in vain. */
    private final Set<Long> tapped = new HashSet<>(), loading = new HashSet<>(), broken = new HashSet<>();
    private final Set<Long> seen = new HashSet<>();
    private final java.util.List<LazyCells> listings = new java.util.ArrayList<>();
    private boolean closed;

    GifShelf(Activity activity, Palette palette, Host host) {
        this.activity = activity;
        this.palette = palette;
        this.host = host;
        saver = new DataSaver(activity);
        pictures.allowCoreThreadTimeOut(true);
    }

    private int dp(int n) { return Math.round(activity.getResources().getDisplayMetrics().density * n); }

    private TextView line() {
        TextView line = new TextView(activity);
        line.setTextColor(palette.muted);
        line.setGravity(Gravity.CENTER);
        line.setPadding(dp(16), dp(8), dp(16), dp(8));
        line.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        return line;
    }

    /** One request for a list, on the worker. The answer comes back only while the shelf is open. */
    private void read(java.util.function.LongFunction<String[]> request, Consumer<String[]> answer) {
        long session = host.handle();
        if (session == 0) {
            answer.accept(null);
            return;
        }
        try {
            reads.execute(() -> {
                String[] lines = null;
                String why = "";
                try {
                    lines = request.apply(session);
                    if (lines == null) {
                        String[] kind = NativeCatalog.gifWhyNative(session);
                        why = kind != null && kind.length > 0 ? kind[0] : "";
                    }
                } catch (RuntimeException | LinkageError unavailable) { lines = null; }
                String[] found = lines;
                String reason = why;
                main.post(() -> {
                    if (closed) return;
                    boolean current = session == host.handle();
                    Log.i(GifPicker.LOG_TAG, GifPicker.searchLine(lastTrending, found == null ? 0 : found.length,
                            found == null || !current, reason));
                    answer.accept(current ? found : null);
                });
            });
        } catch (RejectedExecutionException shut) { answer.accept(null); }
    }

    /** Whether the list asked for last is the trending one; read on the main thread, for the log. */
    private boolean lastTrending;

    /** A preview's drawable: moving where the network is not spared, else its first frame. */
    static Drawable drawable(Context context, byte[] data, int edge, boolean still) {
        try {
            if (!still && Build.VERSION.SDK_INT >= 28) {
                Drawable moving = Moving.decode(data, edge);
                if (moving != null) return moving;
            }
        } catch (IOException | RuntimeException | OutOfMemoryError unreadable) { /* a still one, then */ }
        Bitmap bitmap = WebChatTools.sample(data, edge);
        return bitmap == null ? null : new BitmapDrawable(context.getResources(), bitmap);
    }

    // Keeps references to newer framework classes out of the API 26 path.
    private static final class Moving {
        static Drawable decode(byte[] data, int edge) throws IOException {
            Drawable decoded = ImageDecoder.decodeDrawable(ImageDecoder.createSource(ByteBuffer.wrap(data)),
                    (decoder, info, source) -> {
                        int width = info.getSize().getWidth(), height = info.getSize().getHeight();
                        if (width > 32768 || height > 32768) throw new IllegalArgumentException();
                        int largest = Math.max(width, height);
                        if (largest > edge) decoder.setTargetSampleSize((largest + edge - 1) / edge);
                    });
            if (decoded instanceof AnimatedImageDrawable)
                ((AnimatedImageDrawable) decoded).setRepeatCount(AnimatedImageDrawable.REPEAT_INFINITE);
            return decoded;
        }
    }

    private void play(Drawable drawable) {
        if (Build.VERSION.SDK_INT >= 28 && drawable instanceof AnimatedImageDrawable) ((AnimatedImageDrawable) drawable).start();
    }

    /** The moods under the wall, as Messenger has them: the key, its name, and the words it searches for. */
    private static final PanelKey.Icon[] MOODS = {PanelKey.Icon.TREND, PanelKey.Icon.FACE, PanelKey.Icon.HEART,
            PanelKey.Icon.SAD, PanelKey.Icon.WAVE, PanelKey.Icon.THUMB, PanelKey.Icon.CAKE};
    private static final String[] MOOD_NAMES = {"Trending", "Happy", "Love", "Sad", "Bye", "Thumbs up", "Celebrate"};

    /** The panel's GIF page: a wall of moving previews over the keys of the moods. */
    void page(LinearLayout into) {
        TextView status = line();
        into.addView(status, new LinearLayout.LayoutParams(-1, -2));
        ScrollView scroll = new ScrollView(activity);
        scroll.setVerticalScrollBarEnabled(false);
        GifWall wall = new GifWall(activity, dp(112), dp(4));
        scroll.addView(wall, new ScrollView.LayoutParams(-1, -2));
        into.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        Listing listing = new Listing(new LazyCells(scroll, true, this::bind)) {
            @Override void place(ImageView cell, StickerList.Item item) { wall.add(cell, GifPicker.shape(item.name)); }
            @Override void changed(boolean trending) {
                if (list.items.isEmpty()) {
                    wall.removeAllViews();
                    scroll.scrollTo(0, 0);
                }
                String words = list.busy() ? "" : list.failed() ? "Couldn\u2019t load GIFs. Tap to try again."
                        : list.items.isEmpty() ? "No GIFs to show" : "";
                status.setText(words);
                status.setVisibility(words.isEmpty() ? View.GONE : View.VISIBLE);
            }
        };
        LinearLayout moods = new LinearLayout(activity);
        moods.setPadding(dp(4), 0, dp(4), 0);
        float density = activity.getResources().getDisplayMetrics().density;
        String[] shownWords = {""};
        for (int i = 0; i < MOODS.length; i++) {
            PanelKey key = EmojiGrid.key(activity, MOODS[i], MOOD_NAMES[i], palette, density);
            String words = i == 0 ? "" : MOOD_NAMES[i].toLowerCase(java.util.Locale.ROOT);
            PressMark.round(key, palette);
            key.setOnClickListener(view -> {
                if (closed || view.isSelected()) return;
                for (int k = 0; k < moods.getChildCount(); k++) ((PanelKey) moods.getChildAt(k)).select(moods.getChildAt(k) == view);
                shownWords[0] = words;
                listing.ask(words);
            });
            key.select(i == 0);
            moods.addView(key, new LinearLayout.LayoutParams(0, dp(48), 1));
        }
        into.addView(moods, new LinearLayout.LayoutParams(-1, dp(48)));
        status.setOnClickListener(view -> { if (listing.list.failed()) listing.ask(shownWords[0]); });
        listing.ask("");
    }

    /** A row of the search: the GIFs for its words, or the trending ones for none. */
    MediaSearch.Row row(Runnable changed) {
        HorizontalScrollView scroll = new HorizontalScrollView(activity);
        scroll.setHorizontalScrollBarEnabled(false);
        LinearLayout line = new LinearLayout(activity);
        line.setPadding(dp(12), 0, dp(12), 0);
        scroll.addView(line);
        Listing listing = new Listing(new LazyCells(scroll, false, this::bind)) {
            @Override void place(ImageView cell, StickerList.Item item) {
                LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(Math.round(dp(120) / GifPicker.shape(item.name)), dp(120));
                place.setMarginStart(dp(4));
                place.setMarginEnd(dp(4));
                line.addView(cell, place);
            }
            @Override void changed(boolean trending) {
                if (list.items.isEmpty()) {
                    line.removeAllViews();
                    scroll.scrollTo(0, 0);
                }
                changed.run();
            }
        };
        return new MediaSearch.Row() {
            @Override public View view() { return scroll; }
            @Override public void ask(String words) { listing.ask(words); }
            @Override public boolean busy() { return listing.list.busy(); }
            @Override public boolean failed() { return listing.list.failed(); }
            @Override public boolean empty() { return listing.list.items.isEmpty(); }
        };
    }

    /** One list of GIFs on screen: asked for, laid out, and given its previews as they come into view. */
    private abstract class Listing {
        final StickerList list = new StickerList();
        private final LazyCells cells;

        Listing(LazyCells cells) {
            this.cells = cells;
            listings.add(cells);
        }

        /** Puts one more cell where it belongs. */
        abstract void place(ImageView cell, StickerList.Item item);
        /** The list was emptied for another one, filled, or failed. */
        abstract void changed(boolean trending);

        /** Newer words replace a search still out, and its answer is then dropped. */
        void ask(String words) {
            boolean trending = GifPicker.trending(words);
            lastTrending = trending;
            cells.clear();
            list.reset();
            int ticket = list.ask(false);
            changed(trending);
            read(session -> NativeCatalog.searchGifsNative(session, trending ? "" : words), lines -> {
                if (!list.answer(ticket, lines, false)) return;
                for (StickerList.Item item : list.items) {
                    ImageView cell = cell(item);
                    cells.add(cell, item);
                    place(cell, item);
                }
                changed(trending);
                cells.later();
            });
        }
    }

    private ImageView cell(StickerList.Item item) {
        ImageView cell = new ImageView(activity) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        cell.setScaleType(ImageView.ScaleType.CENTER_CROP);
        GradientDrawable ground = new GradientDrawable();
        ground.setColor(palette.surface);
        ground.setCornerRadius(dp(12));
        cell.setBackground(ground);
        cell.setClipToOutline(true);
        cell.setContentDescription(GifPicker.label(item.name));
        cell.setOnClickListener(view -> {
            if (closed) return;
            // What is on show decides, not the kept bytes: a wall of large GIFs pushes those out of memory.
            if (cell.getDrawable() != null && !(cell.getDrawable() instanceof LoadMark)) host.chosen(item.id);
            else {
                // Held back, or failed: a tap fetches it. Sending takes a second tap, on the picture.
                tapped.add(item.id);
                broken.remove(item.id);
                bind(cell, item);
            }
        });
        return cell;
    }

    private void bind(ImageView cell, StickerList.Item item) {
        long gif = item.id;
        String name = GifPicker.label(item.name);
        Drawable held = shown.get(gif);
        if (held != null) {
            cell.setImageDrawable(held);
            cell.setContentDescription(name);
            if (!saver.sparing()) play(held);
        } else if (files.get(gif) != null) {
            // Its bytes are here and its picture was let go: made again, without asking the network.
            make(gif);
        } else if (broken.contains(gif) || GifPicker.waits(saver.sparing(), false, tapped.contains(gif))) {
            cell.setImageDrawable(new LoadMark(palette.muted, dp(12)));
            cell.setContentDescription(name + ". " + LoadMark.WORDS);
        } else {
            cell.setImageDrawable(null);
            cell.setContentDescription(name + ". Loading");
            make(gif);
        }
    }

    /** Fetches a preview, or makes its picture again from bytes that are still held. */
    private void make(long gif) {
        long session = host.handle();
        byte[] kept = files.get(gif);
        if (closed || kept == null && session == 0 || !loading.add(gif)) return;
        try {
            pictures.execute(() -> {
                byte[] data = kept;
                Drawable made = null;
                try {
                    if (data == null) data = NativeCatalog.gifPreviewNative(session, gif);
                    if (data != null) made = GifShelf.drawable(activity, data, EDGE_PX, saver.sparing());
                } catch (RuntimeException | LinkageError | OutOfMemoryError unavailable) { made = null; }
                byte[] bytes = data;
                Drawable picture = made;
                main.post(() -> {
                    loading.remove(gif);
                    if (closed) return;
                    if (picture != null) {
                        files.put(gif, bytes);
                        shown.put(gif, picture);
                        seen.add(gif);
                    } else {
                        files.remove(gif);
                        broken.add(gif);
                    }
                    for (LazyCells cells : listings) cells.look(false);
                });
            });
        } catch (RejectedExecutionException full) {
            // Asked for again when the list next moves.
            loading.remove(gif);
        }
    }

    /** Drops the previews and whatever is still on its way. */
    void close() {
        if (closed) return;
        closed = true;
        Log.i(GifPicker.LOG_TAG, GifPicker.closeLine(seen.size(), broken.size(), saver.sparing()));
        reads.shutdownNow();
        pictures.shutdownNow();
        files.evictAll();
        shown.evictAll();
    }
}
