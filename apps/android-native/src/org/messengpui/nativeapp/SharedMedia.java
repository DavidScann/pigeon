package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/** The lists behind the shared media screen: paging and withdrawals. No Android classes, host-tested. */
final class SharedMedia {
    /** The codes the reader takes. */
    static final int MEDIA = 0, FILES = 1, LINKS = 2;
    static final int PAGE = 60;
    /** Most messages re-read by one call. */
    static final int CHECK = 200;
    /** The next page is asked for when this few entries are left below the screen. */
    static final int AHEAD = 18;

    /** One line or tile. A message with several links gives several. */
    static final class Entry {
        final NativeInbox.Message row;
        /** The address, on the links list only. */
        final String url;
        /** The file name or kind, on the files list only. */
        final String name;
        /** Bytes, or 0 when unknown. */
        final long size;

        Entry(NativeInbox.Message row, String url, String name, long size) {
            this.row = row;
            this.url = url;
            this.name = name;
            this.size = size;
        }
    }

    static final class Tab {
        final List<Entry> entries = new ArrayList<>();
        private final Set<String> listed = new HashSet<>();
        private String cursor;
        private boolean started;
        boolean loading, failed;

        String cursor() { return cursor; }

        /** Everything saved has been looked at. */
        boolean complete() { return started && cursor == null; }

        /** Whether to read a page now. {@code lastVisible} is the lowest entry on screen, or -1. */
        boolean wantsPage(int lastVisible) {
            if (loading || failed) return false;
            return !started || cursor != null && lastVisible >= entries.size() - AHEAD;
        }

        void loaded(List<Entry> page, String next) {
            loading = false;
            started = true;
            cursor = next;
            Set<String> fresh = new HashSet<>();
            for (Entry entry : page) {
                if (!listed.contains(entry.row.id)) {
                    entries.add(entry);
                    fresh.add(entry.row.id);
                }
            }
            listed.addAll(fresh);
        }

        void failed() {
            loading = false;
            failed = true;
        }

        /** The listed messages, in groups small enough to re-read. */
        List<String[]> checks() {
            Set<String> ids = new java.util.LinkedHashSet<>();
            for (Entry entry : entries) ids.add(entry.row.id);
            List<String> all = new ArrayList<>(ids);
            List<String[]> groups = new ArrayList<>();
            for (int i = 0; i < all.size(); i += CHECK)
                groups.add(all.subList(i, Math.min(all.size(), i + CHECK)).toArray(new String[0]));
            return groups;
        }

        /**
         * Applies a re-read of {@code asked}. A message missing from {@code current} was unsent or removed and
         * leaves the list; the others are replaced, as an edit can change a link. True when anything moved.
         */
        boolean keep(String[] asked, List<Entry> current) {
            Set<String> checked = new HashSet<>();
            for (String id : asked) checked.add(id);
            Map<String, List<Entry>> now = new LinkedHashMap<>();
            for (Entry entry : current) now.computeIfAbsent(entry.row.id, id -> new ArrayList<>()).add(entry);
            List<Entry> next = new ArrayList<>(entries.size());
            Set<String> placed = new HashSet<>();
            boolean changed = false;
            for (Entry old : entries) {
                if (!checked.contains(old.row.id)) {
                    next.add(old);
                    continue;
                }
                if (!placed.add(old.row.id)) continue;
                List<Entry> fresh = now.get(old.row.id);
                if (fresh == null) {
                    listed.remove(old.row.id);
                    changed = true;
                } else {
                    next.addAll(fresh);
                }
            }
            if (next.size() != entries.size()) changed = true;
            for (int i = 0; !changed && i < next.size(); i++) {
                Entry a = entries.get(i), b = next.get(i);
                changed = !a.row.id.equals(b.row.id) || !same(a.url, b.url) || !same(a.name, b.name);
            }
            entries.clear();
            entries.addAll(next);
            return changed;
        }

        private static boolean same(String a, String b) { return a == null ? b == null : a.equals(b); }
    }

    /**
     * A file's name in the list. A plain chat's text is a caption, which may be private and is not a name;
     * an encrypted document keeps its file name there.
     */
    static String fileName(int kind, String body, boolean encrypted, String partName, int parts) {
        String name = null;
        if (partName != null && !partName.trim().isEmpty()) name = AttachmentExport.cleanName(partName);
        else if (kind == NativeInbox.KIND_DOCUMENT && encrypted && body != null && !body.trim().isEmpty())
            name = AttachmentExport.cleanName(body);
        if (name == null) name = NativeInbox.Message.placeholder(kind);
        return parts > 1 ? name + " and " + (parts - 1) + " more" : name;
    }
}
