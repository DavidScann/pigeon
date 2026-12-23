package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.function.Function;

/**
 * Where the media viewer is among one chat's photos and videos, newest first. It holds rows and part names,
 * never a file. The saved gallery is read from the newest end until the opened message is reached, which
 * gives both of its neighbours; older pages follow as they are needed. No Android classes, host-tested.
 */
final class MediaAlbum {
    /** A page of the gallery reader. */
    static final int PAGE = 100;
    /** Most pages one look for newer messages reads. */
    static final int NEWEST_PAGES = 50;
    /** Older pages are asked for when this few entries are left. */
    static final int AHEAD = 3;

    /** One picture or video. */
    static final class Item {
        final NativeInbox.Message row;
        /** Null until the message's attachments have been looked up. */
        final NativeWebSession.Part part;
        /** The session {@link #part} was looked up in: its token is good for that one only. */
        final long session;
        /** Which of the message's photos and videos this is. */
        final int ordinal;

        Item(NativeInbox.Message row) { this(row, null, 0, 0); }

        Item(NativeInbox.Message row, NativeWebSession.Part part, long session, int ordinal) {
            this.row = row;
            this.part = part;
            this.session = session;
            this.ordinal = ordinal;
        }
    }

    /** Listed messages to read again, and the gallery list that should still hold them. */
    static final class Check {
        final int tab;
        final String[] ids;

        Check(int tab, String[] ids) {
            this.tab = tab;
            this.ids = ids;
        }
    }

    /** What a re-read did to the entry on screen. */
    enum Outcome { SAME, MOVED, EMPTY }

    private final List<Item> items = new ArrayList<>();
    private final Set<String> listed = new HashSet<>();
    /** Rows newer than the opened message, waiting for it to be reached. */
    private final List<NativeInbox.Message> newer = new ArrayList<>();
    private final String openedId;
    private final long openedTime;
    private int index;
    private String cursor;
    private boolean located, complete;
    boolean loading, failed;

    /**
     * Every photo and video of the opened message, in the message's order, showing {@code parts[chosen]}.
     */
    MediaAlbum(NativeInbox.Message row, List<NativeWebSession.Part> parts, long session, int chosen) {
        // Newest first also inside a message: its first part counts as its oldest.
        for (int i = parts.size() - 1; i >= 0; i--) items.add(new Item(row, parts.get(i), session, i));
        index = parts.size() - 1 - chosen;
        openedId = row.id;
        openedTime = row.timestampMs;
        listed.add(openedId);
    }

    /**
     * The photos and videos of a list that is complete as it stands, showing {@code parts[chosen]} of
     * {@code opened}, one of {@code rows}. The saved gallery adds nothing older to it.
     */
    static MediaAlbum among(List<NativeInbox.Message> rows, NativeInbox.Message opened,
            List<NativeWebSession.Part> parts, long session, int chosen) {
        MediaAlbum album = new MediaAlbum(opened, parts, session, chosen);
        int at = rows.indexOf(opened);
        List<Item> newer = new ArrayList<>();
        for (int i = 0; i < rows.size(); i++) {
            NativeInbox.Message row = rows.get(i);
            if (!shows(row.kind) || !album.listed.add(row.id)) continue;
            if (i < at) newer.add(new Item(row));
            else album.items.add(new Item(row));
        }
        album.items.addAll(0, newer);
        album.index += newer.size();
        album.located = true;
        album.complete = true;
        return album;
    }

    static boolean shows(int kind) { return kind == NativeInbox.KIND_IMAGE || kind == NativeInbox.KIND_VIDEO; }

    /** The photos and videos among a message's attachments. */
    static List<NativeWebSession.Part> media(NativeWebSession.Part[] parts) {
        List<NativeWebSession.Part> found = new ArrayList<>();
        if (parts != null) for (NativeWebSession.Part part : parts) if (shows(part.kind)) found.add(part);
        return found;
    }

    Item current() { return items.isEmpty() ? null : items.get(index); }
    int size() { return items.size(); }
    int index() { return index; }
    String cursor() { return cursor; }

    boolean has(int step) {
        int next = index + step;
        return step != 0 && next >= 0 && next < items.size();
    }

    /** The neighbour {@code step} away, or null. */
    Item peek(int step) { return has(step) ? items.get(index + step) : null; }

    boolean step(int step) {
        if (!has(step)) return false;
        index += step;
        return true;
    }

    boolean wantsPage() {
        if (loading || failed || complete || items.isEmpty()) return false;
        return !located || index >= items.size() - AHEAD;
    }

    void loaded(NativeInbox.Message[] page, String next) {
        loading = false;
        cursor = next;
        complete = next == null;
        if (items.isEmpty()) return;
        if (located) {
            for (NativeInbox.Message row : page) append(row);
            return;
        }
        for (NativeInbox.Message row : page) {
            if (located) append(row);
            else if (row.id.equals(openedId)) locate();
            else if (row.timestampMs < openedTime) {
                // Past its place without meeting it: the neighbours are the rows either side.
                locate();
                append(row);
            } else newer.add(row);
        }
        if (!located && complete) locate();
    }

    private void locate() {
        located = true;
        List<Item> before = new ArrayList<>(newer.size());
        for (NativeInbox.Message row : newer) if (listed.add(row.id)) before.add(new Item(row));
        newer.clear();
        items.addAll(0, before);
        index += before.size();
    }

    private void append(NativeInbox.Message row) {
        if (listed.add(row.id)) items.add(new Item(row));
    }

    /** Gallery order, newest first: by time, ties by descending ID. */
    private static boolean before(NativeInbox.Message row, NativeInbox.Message other) {
        return row.timestampMs != other.timestampMs ? row.timestampMs > other.timestampMs
                : row.id.compareTo(other.id) > 0;
    }

    /** The newest message listed, or waiting to be; null when nothing is. */
    NativeInbox.Message newest() {
        if (items.isEmpty()) return null;
        return located || newer.isEmpty() ? items.get(0).row : newer.get(0);
    }

    /**
     * The rows from the newest end of the gallery down to {@code mark}. {@code read} takes a cursor, null for
     * the newest end. Null when a page can't be read or {@code mark} is too far down: a part of the way would
     * leave a hole that the older pages never fill. Worker only.
     */
    static NativeInbox.Message[] head(Function<String, NativeGallery.Page> read, NativeInbox.Message mark) {
        List<NativeInbox.Message> found = new ArrayList<>();
        String next = null;
        for (int pages = 0; pages < NEWEST_PAGES; pages++) {
            NativeGallery.Page page = read.apply(next);
            if (page == null) return null;
            boolean reached = false;
            for (NativeInbox.Message row : page.rows) {
                found.add(row);
                if (!before(row, mark)) reached = true;
            }
            next = page.next;
            if (reached || next == null) return found.toArray(new NativeInbox.Message[0]);
        }
        return null;
    }

    /**
     * Lists what the newest end of the gallery now holds and this did not, each at its place in time. The
     * entry on screen stays the same entry. Rows below the oldest one listed are left to the older pages.
     * Returns how many messages were added.
     */
    int arrived(NativeInbox.Message[] rows) {
        if (items.isEmpty()) return 0;
        int added = 0;
        for (NativeInbox.Message row : rows) {
            if (listed.contains(row.id)) continue;
            if (!located) {
                // Waits with the other newer rows until the opened message is reached.
                if (!before(row, items.get(0).row) || newer.stream().anyMatch(old -> old.id.equals(row.id))) continue;
                int at = 0;
                while (at < newer.size() && !before(row, newer.get(at))) at++;
                newer.add(at, row);
            } else {
                int at = 0;
                while (at < items.size() && !before(row, items.get(at).row)) at++;
                if (at == items.size() && !complete) continue;
                items.add(at, new Item(row));
                listed.add(row.id);
                if (at <= index) index++;
            }
            added++;
        }
        return added;
    }

    /** A new screen takes this over: a read the old one was waiting for will not arrive. */
    void resume() {
        loading = false;
        failed = false;
    }

    /**
     * Fills in the entry on screen once its message's photos and videos are known. Several become entries of
     * their own: arriving from a newer message lands on the last one, otherwise on the first.
     */
    void resolved(List<NativeWebSession.Part> parts, long session, int arrived) {
        Item old = current();
        if (old == null || parts.isEmpty()) return;
        if (old.part != null) {
            // The same attachment looked up again in a new session.
            if (old.ordinal < parts.size())
                items.set(index, new Item(old.row, parts.get(old.ordinal), session, old.ordinal));
            return;
        }
        List<Item> made = new ArrayList<>(parts.size());
        for (int i = parts.size() - 1; i >= 0; i--) made.add(new Item(old.row, parts.get(i), session, i));
        items.remove(index);
        items.addAll(index, made);
        if (arrived != ViewerMath.OLDER) index += made.size() - 1;
    }

    /** The listed messages, in groups small enough to re-read. */
    List<Check> checks() {
        Set<String> media = new java.util.LinkedHashSet<>(), files = new java.util.LinkedHashSet<>();
        for (Item item : items) group(item.row, media, files);
        for (NativeInbox.Message row : newer) group(row, media, files);
        List<Check> checks = new ArrayList<>();
        add(checks, SharedMedia.MEDIA, media);
        add(checks, SharedMedia.FILES, files);
        return checks;
    }

    /** A message that also holds a document can be listed under Files; a sticker is listed nowhere. */
    private static void group(NativeInbox.Message row, Set<String> media, Set<String> files) {
        // A message that is not saved is in no saved list: see elsewhere().
        if (row.unsaved) return;
        if (shows(row.kind)) media.add(row.id);
        else if (row.kind == NativeInbox.KIND_DOCUMENT || row.kind == NativeInbox.KIND_AUDIO
                || row.kind == NativeInbox.KIND_VOICE) files.add(row.id);
    }

    /** The listed messages that are not saved here, or null. Whether they are still there, the session knows. */
    List<NativeInbox.Message> elsewhere() {
        List<NativeInbox.Message> rows = new ArrayList<>();
        Set<String> ids = new HashSet<>();
        for (Item item : items) if (item.row.unsaved && ids.add(item.row.id)) rows.add(item.row);
        return rows.isEmpty() ? null : rows;
    }

    private static void add(List<Check> checks, int tab, Set<String> ids) {
        List<String> all = new ArrayList<>(ids);
        for (int i = 0; i < all.size(); i += SharedMedia.CHECK)
            checks.add(new Check(tab,
                    all.subList(i, Math.min(all.size(), i + SharedMedia.CHECK)).toArray(new String[0])));
    }

    /**
     * Applies a re-read. A message of {@code asked} that is missing from {@code present} was unsent or removed:
     * it leaves, and when it was on screen the next older one takes its place, else the next newer one.
     */
    Outcome keep(Check asked, Set<String> present) {
        Set<String> gone = new HashSet<>();
        for (String id : asked.ids) if (!present.contains(id)) gone.add(id);
        if (gone.isEmpty() || items.isEmpty()) return items.isEmpty() ? Outcome.EMPTY : Outcome.SAME;
        newer.removeIf(row -> gone.contains(row.id));
        boolean moved = gone.contains(items.get(index).row.id);
        int survivorsBefore = 0;
        for (int i = 0; i < index; i++) if (!gone.contains(items.get(i).row.id)) survivorsBefore++;
        items.removeIf(item -> gone.contains(item.row.id));
        listed.removeAll(gone);
        if (items.isEmpty()) {
            index = 0;
            return Outcome.EMPTY;
        }
        index = Math.min(survivorsBefore, items.size() - 1);
        return moved ? Outcome.MOVED : Outcome.SAME;
    }
}
