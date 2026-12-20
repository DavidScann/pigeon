package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/**
 * The recent-stickers list of one account: at most {@link #CAP} {@code (thread, message id)} pairs, newest
 * first by message time, never the same pair twice. Only references are kept, never sticker bytes; the
 * sticker itself is fetched again from the session when the tray opens. The list lives in the
 * SharedPreferences file {@link #preferencesName}, which sign-out clears. Pure logic; no Android classes.
 */
final class StickerRecents {
    static final int CAP = 24;
    private static final int MAX_FIELD = 256;
    private static final String KEY = "recent";

    static final class Entry {
        final String thread, id;
        final long timestampMs;
        Entry(String thread, String id, long timestampMs) {
            this.thread = thread; this.id = id; this.timestampMs = timestampMs;
        }
        @Override public boolean equals(Object other) {
            return other instanceof Entry && ((Entry) other).thread.equals(thread) && ((Entry) other).id.equals(id);
        }
        @Override public int hashCode() { return thread.hashCode() * 31 + id.hashCode(); }
    }

    /** Where the serialized list is kept. */
    interface Store {
        String read();
        void write(String value);
    }

    private final Store store;
    private List<Entry> entries;

    StickerRecents(Store store) { this.store = store; }

    /** One preferences file per account, so accounts never see each other's stickers. Null for an unusable account. */
    static String preferencesName(String account) {
        if (account == null || account.isEmpty()) return null;
        return "stickers-" + account;
    }

    /** The saved list, newest first. A copy; changing it changes nothing stored. */
    List<Entry> list() {
        if (entries == null) entries = parse(store.read());
        return new ArrayList<>(entries);
    }

    /**
     * Remembers one sticker. True when the list changed (and was saved). A sticker already in the list keeps one
     * place, with the newest time seen for it; one older than all of a full list is not added.
     */
    boolean record(String thread, String id, long timestampMs) {
        if (!usable(thread) || !usable(id) || timestampMs < 0) return false;
        List<Entry> current = list();
        Entry fresh = new Entry(thread, id, timestampMs);
        int existing = current.indexOf(fresh);
        if (existing >= 0) {
            if (current.get(existing).timestampMs >= timestampMs) return false;
            current.remove(existing);
        }
        int at = 0;
        while (at < current.size() && current.get(at).timestampMs >= timestampMs) at++;
        if (at >= CAP) return false;
        current.add(at, fresh);
        while (current.size() > CAP) current.remove(current.size() - 1);
        entries = current;
        store.write(serialize(current));
        return true;
    }

    /** Forgets everything for this account. */
    void clear() {
        entries = new ArrayList<>();
        store.write("");
    }

    private static boolean usable(String value) {
        if (value == null || value.isEmpty() || value.length() > MAX_FIELD) return false;
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            if (c < 32 || c == 127) return false;
        }
        return true;
    }

    static String serialize(List<Entry> list) {
        StringBuilder out = new StringBuilder();
        for (Entry entry : list) {
            if (out.length() > 0) out.append('\n');
            out.append(entry.thread).append('\t').append(entry.id).append('\t').append(entry.timestampMs);
        }
        return out.toString();
    }

    /** Reads a stored list defensively: bad lines are dropped, order and cap are re-applied. */
    static List<Entry> parse(String stored) {
        List<Entry> out = new ArrayList<>();
        if (stored == null || stored.isEmpty() || stored.length() > 64 * 1024) return out;
        for (String line : stored.split("\n")) {
            String[] part = line.split("\t", -1);
            if (part.length != 3 || !usable(part[0]) || !usable(part[1])) continue;
            long time;
            try { time = Long.parseLong(part[2]); } catch (NumberFormatException bad) { continue; }
            if (time < 0) continue;
            Entry entry = new Entry(part[0], part[1], time);
            if (!out.contains(entry)) out.add(entry);
        }
        // A stable sort keeps stored order among equal times.
        Collections.sort(out, (a, b) -> Long.compare(b.timestampMs, a.timestampMs));
        while (out.size() > CAP) out.remove(out.size() - 1);
        return out;
    }
}
