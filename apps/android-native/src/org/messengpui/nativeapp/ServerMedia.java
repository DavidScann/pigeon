package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/**
 * The server part of one visit to a plain chat's media, files and links: when to ask, what came back and how
 * it joins what is saved. Its entries are kept in memory only. A page is asked for when a list is first
 * opened, and after that only for a scroll or a tap. No Android classes, host-tested.
 */
final class ServerMedia {
    /** The native visit, as {@link NativeSharedMedia} gives it. */
    interface Port {
        /** The running session, or 0. */
        long handle();
        long open(long handle, String thread);
        boolean more(long handle, long visit, int list);
        String[] result(long handle, long visit, int list);
        void close(long handle, long visit);
    }

    static final long POLL_MS = 250;
    private static final int LISTS = 3, HEADER = 4, FIELDS = 6;

    private final Port port;
    private final String thread;
    private final List<List<SharedMedia.Entry>> lists = new ArrayList<>(LISTS);
    private final boolean[] asked = new boolean[LISTS], more = new boolean[LISTS], failed = new boolean[LISTS],
            armed = new boolean[LISTS];
    private final int[] answers = new int[LISTS];
    private long session, visit;
    /** The list whose request is open, or -1. */
    private int asking = -1;
    /** The chat is not one the server is asked about. */
    private boolean off;
    private String report;

    ServerMedia(String thread, Port port) {
        this.thread = thread;
        this.port = port;
        for (int i = 0; i < LISTS; i++) lists.add(Collections.emptyList());
        forget();
    }

    private void forget() {
        for (int i = 0; i < LISTS; i++) {
            lists.set(i, Collections.emptyList());
            asked[i] = failed[i] = false;
            more[i] = true;
            answers[i] = 0;
        }
        visit = 0;
        asking = -1;
    }

    /** An encrypted chat: the server is never asked. */
    void off() { off = true; }

    /** The person opened this list. Only its first page follows from that. */
    void opened(int list) { if (!asked[list]) armed[list] = true; }

    /** The person scrolled this list. */
    void scrolled(int list) { armed[list] = true; }

    /** The person tapped for more, or to try again. */
    void tapped(int list) {
        failed[list] = false;
        armed[list] = true;
    }

    boolean loading(int list) { return asking == list; }
    boolean failed(int list) { return !off && failed[list]; }
    /** Another page may be asked for, and one was asked for before. */
    boolean offersMore(int list) { return !off && asked[list] && more[list] && !failed[list] && asking != list; }
    /** The server has nothing older to give this list. */
    boolean ended(int list) { return !off && asked[list] && !more[list] && !failed[list] && asking != list; }
    List<SharedMedia.Entry> entries(int list) { return lists.get(list); }

    /**
     * Asks for one page of {@code list} when the person's last move calls for it: everything saved is listed,
     * the view is near its end and its own request is not open. Another list's request makes way and is made
     * again when that list is shown. True when what is shown changed.
     */
    boolean want(int list, boolean savedAll, boolean nearEnd) {
        if (off || asking == list || !armed[list] || !savedAll || !nearEnd || !more[list] || failed[list]) return false;
        armed[list] = false;
        if (asking >= 0) armed[asking] = true;
        asking = -1;
        long now = port.handle();
        if (now != 0 && (now != session || visit == 0)) {
            // Another session knows nothing of the last one's entries.
            forget();
            session = now;
            visit = port.open(now, thread);
        }
        asked[list] = true;
        if (now == 0 || visit == 0 || !port.more(now, visit, list)) failed[list] = true;
        else asking = list;
        return true;
    }

    /** Reads the answer to the open request. True when what is shown changed. */
    boolean poll() {
        if (visit == 0) return false;
        if (port.handle() != session) {
            forget();
            return true;
        }
        if (asking < 0) return false;
        int list = asking;
        String[] result = port.result(session, visit, list);
        if (result != null && result.length > 0 && "pending".equals(result[0])) return false;
        asking = -1;
        if (!valid(result)) {
            failed[list] = true;
            return true;
        }
        if ("unsupported".equals(result[0])) off = true;
        failed[list] = "failed".equals(result[0]);
        int count = number(result[2]);
        if (count > answers[list]) report = result[3];
        answers[list] = count;
        refresh();
        return true;
    }

    /**
     * Reads again what the server gave, so that an unsent or removed message leaves the lists. True when what is
     * shown changed.
     */
    boolean refresh() {
        if (visit == 0) return false;
        if (port.handle() != session) {
            forget();
            return true;
        }
        boolean changed = false;
        for (int list = 0; list < LISTS; list++) {
            String[] result = port.result(session, visit, list);
            if (!valid(result)) continue;
            boolean next = "1".equals(result[1]);
            if (more[list] != next) {
                more[list] = next;
                changed = true;
            }
            List<SharedMedia.Entry> found = read(list, result);
            if (!same(found, lists.get(list))) {
                lists.set(list, found);
                changed = true;
            }
        }
        return changed;
    }

    /** What the last answered page held, without content, once; else null. */
    String takeReport() {
        String line = report;
        report = null;
        return line;
    }

    /** The screen closed. */
    void close() {
        if (visit != 0) port.close(session, visit);
        forget();
    }

    private static boolean valid(String[] result) {
        return result != null && result.length >= HEADER && (result.length - HEADER) % FIELDS == 0;
    }

    private static int number(String text) {
        try { return Integer.parseInt(text); } catch (NumberFormatException ignored) { return 0; }
    }

    private List<SharedMedia.Entry> read(int list, String[] result) {
        List<SharedMedia.Entry> found = new ArrayList<>();
        Set<String> seen = new HashSet<>();
        for (int i = HEADER; i < result.length; i += FIELDS) {
            String id = result[i], name = result[i + 4], url = result[i + 5];
            long at;
            int kind;
            try {
                at = Long.parseLong(result[i + 1]);
                kind = Integer.parseInt(result[i + 2]);
            } catch (NumberFormatException ignored) {
                continue;
            }
            if (id == null || id.isEmpty() || !seen.add(id)) continue;
            NativeInbox.Message row = new NativeInbox.Message(id, thread, "", "", at, kind);
            row.unsaved = !"1".equals(result[i + 3]);
            if (list == SharedMedia.LINKS) {
                if (url != null && !url.isEmpty()) found.add(new SharedMedia.Entry(row, url, null, 0));
            } else if (list == SharedMedia.FILES) {
                found.add(new SharedMedia.Entry(row, null, SharedMedia.fileName(kind, "", false, name, 1), 0));
            } else {
                found.add(new SharedMedia.Entry(row, null, null, 0));
            }
        }
        Collections.sort(found, NEWEST);
        return Collections.unmodifiableList(found);
    }

    private static final Comparator<SharedMedia.Entry> NEWEST = (a, b) -> a.row.timestampMs != b.row.timestampMs
            ? Long.compare(b.row.timestampMs, a.row.timestampMs) : b.row.id.compareTo(a.row.id);

    private static boolean same(List<SharedMedia.Entry> a, List<SharedMedia.Entry> b) {
        if (a.size() != b.size()) return false;
        for (int i = 0; i < a.size(); i++) {
            SharedMedia.Entry x = a.get(i), y = b.get(i);
            if (!x.row.id.equals(y.row.id) || x.row.unsaved != y.row.unsaved) return false;
        }
        return true;
    }

    /**
     * One list, newest first. {@code saved} keeps its own order, a server entry of a saved message is left out,
     * and a server entry goes before the first older saved one.
     */
    static List<SharedMedia.Entry> merge(List<SharedMedia.Entry> saved, List<SharedMedia.Entry> server) {
        if (server.isEmpty()) return new ArrayList<>(saved);
        Set<String> ids = new HashSet<>();
        for (SharedMedia.Entry entry : saved) ids.add(entry.row.id);
        List<SharedMedia.Entry> out = new ArrayList<>(saved.size() + server.size());
        int next = 0;
        for (SharedMedia.Entry entry : saved) {
            for (; next < server.size() && server.get(next).row.timestampMs > entry.row.timestampMs; next++) {
                if (!ids.contains(server.get(next).row.id)) out.add(server.get(next));
            }
            out.add(entry);
        }
        for (; next < server.size(); next++) {
            if (!ids.contains(server.get(next).row.id)) out.add(server.get(next));
        }
        return out;
    }
}
