package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.function.Consumer;
import java.util.function.Supplier;
import java.util.function.ToIntFunction;

/**
 * The recent photos and videos of the attach sheet: which pages are loaded, which items are selected and in what
 * order. No Android types. Every call is made on the main thread; only {@link Source} runs off it.
 *
 * <p>Newest first means the order Android added them in, so a page is found by key and costs the same however
 * large the gallery is.
 */
final class GalleryModel {
    /** Rows asked for at a time. */
    static final int PAGE = 60;
    /** How close to the last loaded row the grid gets before the next page is asked for. */
    static final int AHEAD = 24;

    static final class Item {
        final long id;
        /** Boxed once, so that looking a thumbnail up while scrolling allocates nothing. */
        final Long key;
        final boolean video;
        /** Length of a video, or empty when it is not known yet. Written on the worker that reads it. */
        volatile String length;
        /** "Photo, 3 May 2026 14:05", for a screen reader. */
        final String spoken;

        Item(long id, boolean video, String length, String spoken) {
            this.id = id;
            this.key = id;
            this.video = video;
            this.length = length;
            this.spoken = spoken;
        }
    }

    /** Both calls run on a worker. Each is one query. */
    interface Source {
        /** Up to {@code limit} items added before {@code before}, newest first. */
        List<Item> page(long before, int limit);
        /** Which of these still exist and may be read. */
        Set<Long> present(long[] ids);
    }

    interface Runner {
        /** Does {@code work} off the main thread and hands its result to {@code done} on it. */
        <T> void run(Supplier<T> work, Consumer<T> done);
    }

    interface Listener {
        /** The rows changed. */
        void changed();
        /** Only the selection changed. */
        void picked();
        /** Selected items that no longer exist were dropped. */
        void gone(int number);
    }

    private static final class Loaded {
        List<Item> rows;
        Set<Long> present;
    }

    private final Source source;
    private final Runner runner;
    private final Listener listener;
    private final int most;
    private final List<Item> rows = new ArrayList<>();
    private final List<Item> selected = new ArrayList<>();
    private boolean loading, stale, end, closed;

    GalleryModel(Source source, Runner runner, Listener listener, int most) {
        this.source = source;
        this.runner = runner;
        this.listener = listener;
        this.most = most;
    }

    int size() { return rows.size(); }

    Item at(int position) { return rows.get(position); }

    int most() { return most; }

    int count() { return selected.size(); }

    /** The place of an item in the order of sending, from 1, or 0 when it is not selected. */
    int order(long id) {
        for (int i = 0; i < selected.size(); i++) if (selected.get(i).id == id) return i + 1;
        return 0;
    }

    List<Item> selected() { return new ArrayList<>(selected); }

    /** Selects or takes out. False when the item would be one more than a send takes. */
    boolean toggle(Item item) {
        int at = order(item.id);
        if (at > 0) selected.remove(at - 1);
        else if (selected.size() >= most) return false;
        else selected.add(item);
        listener.picked();
        return true;
    }

    void start() {
        if (rows.isEmpty() && !end) next();
    }

    /** The grid is showing the row at {@code position}. */
    void showing(int position) {
        if (!loading && !end && position >= rows.size() - AHEAD) next();
    }

    private void next() {
        if (closed || loading) return;
        loading = true;
        long before = rows.isEmpty() ? Long.MAX_VALUE : rows.get(rows.size() - 1).id;
        runner.run(() -> source.page(before, PAGE), page -> {
            loading = false;
            if (closed) return;
            // What changed meanwhile is read again as a whole, this page included.
            if (stale) { reload(); return; }
            end = page == null || page.size() < PAGE;
            if (page != null) rows.addAll(page);
            listener.changed();
        });
    }

    /** The gallery or what may be read of it changed. */
    void reload() {
        if (closed) return;
        if (loading) { stale = true; return; }
        loading = true;
        stale = false;
        int limit = Math.max(PAGE, rows.size());
        long[] ids = new long[selected.size()];
        for (int i = 0; i < ids.length; i++) ids[i] = selected.get(i).id;
        runner.run(() -> {
            Loaded loaded = new Loaded();
            loaded.rows = source.page(Long.MAX_VALUE, limit);
            // A selected item can be older than the rows read again, so it is asked for by itself.
            loaded.present = ids.length == 0 ? Collections.<Long>emptySet() : source.present(ids);
            return loaded;
        }, loaded -> {
            loading = false;
            if (closed) return;
            if (stale) { reload(); return; }
            // A failed query changes nothing.
            if (loaded == null || loaded.rows == null || loaded.present == null) return;
            rows.clear();
            rows.addAll(loaded.rows);
            end = loaded.rows.size() < limit;
            int dropped = 0;
            for (Iterator<Item> one = selected.iterator(); one.hasNext(); ) {
                Item item = one.next();
                // One selected after the question was put is not judged by its answer.
                if (asked(ids, item.id) && !loaded.present.contains(item.key)) {
                    one.remove();
                    dropped++;
                }
            }
            listener.changed();
            if (dropped > 0) listener.gone(dropped);
        });
    }

    private static boolean asked(long[] ids, long id) {
        for (long one : ids) if (one == id) return true;
        return false;
    }

    void close() {
        closed = true;
        rows.clear();
        selected.clear();
    }

    /** "0:07", "12:30" or "1:02:03". Empty for an unknown length. */
    static String length(long millis) {
        if (millis <= 0) return "";
        long seconds = (millis + 500) / 1000, hours = seconds / 3600, minutes = seconds / 60 % 60;
        return hours > 0 ? String.format(Locale.ROOT, "%d:%02d:%02d", hours, minutes, seconds % 60)
                : String.format(Locale.ROOT, "%d:%02d", minutes, seconds % 60);
    }

    static String send(int number) { return "Send (" + number + ")"; }

    static String tooMany(int most) { return "You may not select more than " + most + " photos and videos"; }

    static String goneWords(int number) {
        return number == 1 ? "A selected photo or video is gone and was taken out"
                : number + " selected photos or videos are gone and were taken out";
    }

    /** What a screen reader says for a cell. */
    static String spoken(Item item, int order) {
        String length = item.length;
        return item.spoken + (length.isEmpty() ? "" : ", " + length)
                + (order > 0 ? ", selected, number " + order : ", Not selected");
    }

    /** Columns of the grid: three, or four where each still has room. */
    static int columns(int widthDp) { return widthDp >= 400 ? 4 : 3; }

    /** Thumbnails, up to a number of bytes, the longest unused going first. */
    static final class Cache<V> {
        private final LinkedHashMap<Long, V> kept = new LinkedHashMap<>(64, .75f, true);
        private final ToIntFunction<V> weight;
        private final long limit;
        private long bytes;

        Cache(long limit, ToIntFunction<V> weight) {
            this.limit = limit;
            this.weight = weight;
        }

        V get(Long key) { return kept.get(key); }

        void put(Long key, V value) {
            V old = kept.put(key, value);
            if (old != null) bytes -= weight.applyAsInt(old);
            bytes += weight.applyAsInt(value);
            Iterator<Map.Entry<Long, V>> eldest = kept.entrySet().iterator();
            while (bytes > limit && eldest.hasNext()) {
                bytes -= weight.applyAsInt(eldest.next().getValue());
                eldest.remove();
            }
        }

        int size() { return kept.size(); }

        long bytes() { return bytes; }

        void clear() {
            kept.clear();
            bytes = 0;
        }
    }
}
