package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * Which pictures of a chat move. At most {@link #LIMIT} at once in a chat, only while more than half on screen, and only
 * where the phone allows motion; every other one keeps its still. A view that scrolls off or is given another
 * message loses its animation and decoder at once. New ones start a moment after the list comes to rest, so a
 * fling starts none. Nothing is scheduled when no view could move. Main thread only, but for {@link Clip}.
 */
final class ChatMotion<V> {
    static final int LIMIT = 8;
    /** A video holds a decoder of the phone, which has few: two may play at once. */
    static final int VIDEO_COST = 3;
    static final long SETTLE_MS = 200;
    /** Marks a view laid over a still to move on, so that the row can carry it along. */
    static final Object OVERLAY = new Object();
    /** A larger file stays a still. */
    static final int MAX_FILE = 3 * 1024 * 1024;
    /** Frames are decoded to at most this edge: about half a megabyte each. */
    static final int EDGE = 360;
    /** A wider or taller source stays a still: its decoder holds a whole canvas, here at most 4 MiB. */
    static final int MAX_SOURCE_EDGE = 1024;
    /** Files kept for rows that scroll back, so that they are not read or downloaded again. */
    static final int KEPT_BYTES = 4 * 1024 * 1024;
    private static final int STILLS = 64;

    /** A prepared animation. {@code stop} releases it, whether or not it was started. */
    interface Mover {
        void start();
        void stop();
    }

    /** One row's picture that may move. */
    interface Clip {
        /** On a worker: reads and decodes. Null when it does not move or cannot. */
        Mover prepare();
        /** How many of the places it takes. */
        default int cost() { return 1; }
    }

    interface Host<V> {
        /** Whether this phone and its settings allow motion now. */
        boolean allowed();
        /** Where the view's lower edge is on screen, or -1 when less than half of it shows. */
        int shows(V view);
        /** False when the worker has no room. */
        boolean work(Runnable task);
        void post(Runnable task);
        void later(Runnable task, long delay);
        void cancel(Runnable task);
    }

    private static final class Item {
        final String key;
        Clip clip;
        Mover mover;
        boolean starting;
        int ticket;
        Item(String key, Clip clip) {
            this.key = key;
            this.clip = clip;
        }
    }

    private final Host<V> host;
    /** The bound views that could move. A list has few of them. */
    private final Map<V, Item> items = new LinkedHashMap<>();
    /** Messages found not to move, or not to be had, since the chat was opened. */
    private final Set<String> stills = new LinkedHashSet<>();
    private final Runnable settle = this::fill;

    private final int limit;

    ChatMotion(Host<V> host) { this(host, LIMIT); }

    ChatMotion(Host<V> host, int limit) {
        this.host = host;
        this.limit = limit;
    }

    /** {@code view} shows the message {@code key}, which may move. Bound again, it goes on as it was. */
    void offer(V view, String key, Clip clip) {
        Item item = items.get(view);
        if (item != null && item.key.equals(key)) {
            item.clip = clip;
            return;
        }
        drop(view);
        if (!stills.contains(key)) items.put(view, new Item(key, clip));
    }

    /** Whether this view shows this message's animation now, so that its still must not be put back. */
    boolean moving(V view, String key) {
        Item item = items.get(view);
        return item != null && item.mover != null && item.key.equals(key);
    }

    /** Lets go of a view unless it goes on showing {@code key}. */
    void keep(V view, String key) {
        Item item = items.get(view);
        if (item != null && !item.key.equals(key)) drop(view);
    }

    /** The view shows something else now. */
    void drop(V view) {
        Item item = items.remove(view);
        if (item != null) halt(item);
    }

    /** The list moved or was laid out: what left the screen stops now, what arrived starts soon. */
    void place() {
        host.cancel(settle);
        if (items.isEmpty()) return;
        boolean allowed = host.allowed(), waiting = false;
        for (Map.Entry<V, Item> entry : items.entrySet()) {
            Item item = entry.getValue();
            if (!allowed || host.shows(entry.getKey()) < 0) halt(item);
            else if (item.mover == null && !item.starting) waiting = true;
        }
        if (waiting) host.later(settle, SETTLE_MS);
    }

    /** The screen is away or covered: everything stops and nothing is scheduled. */
    void rest() {
        host.cancel(settle);
        for (Item item : items.values()) halt(item);
    }

    void clear() {
        rest();
        items.clear();
        stills.clear();
    }

    private void halt(Item item) {
        item.ticket++;
        item.starting = false;
        if (item.mover != null) item.mover.stop();
        item.mover = null;
    }

    /** Gives the free places to the newest waiting pictures on screen. */
    private void fill() {
        if (!host.allowed()) return;
        int busy = 0;
        List<Map.Entry<V, Item>> waiting = new ArrayList<>();
        for (Map.Entry<V, Item> entry : items.entrySet()) {
            Item item = entry.getValue();
            if (item.mover != null || item.starting) busy += item.clip.cost();
            else if (host.shows(entry.getKey()) >= 0) waiting.add(entry);
        }
        waiting.sort((a, b) -> Integer.compare(host.shows(b.getKey()), host.shows(a.getKey())));
        for (int i = 0; i < waiting.size() && busy < limit; i++) {
            int cost = waiting.get(i).getValue().clip.cost();
            if (busy + cost > limit) continue;
            busy += cost;
            start(waiting.get(i).getKey(), waiting.get(i).getValue());
        }
    }

    private void start(V view, Item item) {
        int ticket = ++item.ticket;
        Clip clip = item.clip;
        item.starting = host.work(() -> {
            Mover made = null;
            try { made = clip.prepare(); }
            catch (RuntimeException | LinkageError | OutOfMemoryError unavailable) { /* It stays still. */ }
            Mover mover = made;
            host.post(() -> ready(view, item, ticket, mover));
        });
    }

    private void ready(V view, Item item, int ticket, Mover mover) {
        if (items.get(view) != item || item.ticket != ticket) {
            if (mover != null) mover.stop();
            return;
        }
        item.starting = false;
        if (mover == null) {
            items.remove(view);
            stills.add(item.key);
            Iterator<String> oldest = stills.iterator();
            if (stills.size() > STILLS && oldest.hasNext()) {
                oldest.next();
                oldest.remove();
            }
            fill();
        } else if (!host.allowed() || host.shows(view) < 0) {
            mover.stop();
        } else {
            item.mover = mover;
            mover.start();
        }
    }

    /** Whether a file's own header says it can move: a GIF, or a WebP with its animation flag. */
    static boolean animated(byte[] data) {
        if (data == null || data.length < 21) return false;
        if (ascii(data, 0, "GIF87a") || ascii(data, 0, "GIF89a")) return true;
        return ascii(data, 0, "RIFF") && ascii(data, 8, "WEBPVP8X") && (data[20] & 2) != 0;
    }

    private static boolean ascii(byte[] data, int at, String text) {
        for (int i = 0; i < text.length(); i++) if (data[at + i] != text.charAt(i)) return false;
        return true;
    }

    /** Files by key, oldest out first, wiped as they leave. Any thread. */
    static final class Files {
        private final LinkedHashMap<String, byte[]> held = new LinkedHashMap<>(16, .75f, true);
        private final int budget;
        private int bytes, era;

        Files(int budget) { this.budget = budget; }

        /** Taken before a file is read, so that one read for a chat since left is not kept. */
        synchronized int era() { return era; }

        /** A copy for the caller, who wipes it, or null. */
        synchronized byte[] get(String key) {
            byte[] found = held.get(key);
            return found == null ? null : found.clone();
        }

        /** Keeps a copy, when it fits at all. */
        synchronized void put(String key, byte[] file, int era) {
            if (era != this.era || file.length > budget) return;
            forget(held.put(key, file.clone()));
            bytes += file.length;
            Iterator<byte[]> oldest = held.values().iterator();
            while (bytes > budget && oldest.hasNext()) {
                byte[] out = oldest.next();
                oldest.remove();
                forget(out);
            }
        }

        synchronized int bytes() { return bytes; }

        /** Lets go of all but these. */
        synchronized void keep(java.util.Set<String> keys) {
            Iterator<Map.Entry<String, byte[]>> all = held.entrySet().iterator();
            while (all.hasNext()) {
                Map.Entry<String, byte[]> one = all.next();
                if (keys.contains(one.getKey())) continue;
                byte[] out = one.getValue();
                all.remove();
                forget(out);
            }
        }

        synchronized void clear() {
            era++;
            for (byte[] file : held.values()) Arrays.fill(file, (byte)0);
            held.clear();
            bytes = 0;
        }

        private void forget(byte[] file) {
            if (file == null) return;
            bytes -= file.length;
            Arrays.fill(file, (byte)0);
        }
    }
}
