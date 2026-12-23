package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/**
 * A list of stickers or packs read page by page. One read is out at a time, an answer to an earlier list
 * is dropped, and a failed page leaves what is shown. Pure logic; used on one thread.
 */
final class StickerList {
    static final int MOST = 600;

    static final class Item {
        final long id;
        final String name;

        Item(long id, String name) {
            this.id = id;
            this.name = name;
        }
    }

    final List<Item> items = new ArrayList<>();
    private final Set<Long> held = new HashSet<>();
    private int ticket;
    private boolean busy, more, failed;

    boolean busy() { return busy; }
    /** Whether a further page can be asked for. */
    boolean more() { return more; }
    boolean failed() { return failed; }

    /** Empties the list for another one. */
    void reset() {
        ticket++;
        items.clear();
        held.clear();
        busy = more = failed = false;
    }

    /**
     * Starts a read of the first page, or of the {@code next} one: the number its answer comes back with,
     * or 0 when there is nothing to ask.
     */
    int ask(boolean next) {
        if (busy || next && !more) return 0;
        if (!next) reset();
        busy = true;
        failed = false;
        return ++ticket;
    }

    /**
     * Takes the answer of read {@code asked}: null for none. With {@code paged}, the first line says
     * whether there is more. False when the answer is for an earlier list.
     */
    boolean answer(int asked, String[] lines, boolean paged) {
        if (asked != ticket || !busy) return false;
        busy = false;
        if (lines == null || paged && lines.length == 0) {
            failed = true;
            return true;
        }
        int added = 0;
        for (int i = paged ? 1 : 0; i < lines.length && items.size() < MOST; i++) {
            Item item = read(lines[i]);
            if (item != null && held.add(item.id)) {
                items.add(item);
                added++;
            }
        }
        // A page that adds nothing ends the list, so that "More" cannot go round for ever.
        more = paged && "1".equals(lines[0]) && added > 0 && items.size() < MOST;
        return true;
    }

    private static Item read(String line) {
        if (line == null) return null;
        int tab = line.indexOf('\t');
        if (tab < 1) return null;
        try {
            long id = Long.parseLong(line.substring(0, tab));
            return id > 0 ? new Item(id, line.substring(tab + 1)) : null;
        } catch (NumberFormatException unreadable) { return null; }
    }

    /** Whether a sticker's picture stays unfetched until it is tapped. */
    static boolean waits(boolean sparing, boolean held, boolean tapped) { return sparing && !held && !tapped; }
}
