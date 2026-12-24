package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.function.Predicate;

/**
 * Which messages of a history share a row of pictures. Pure: it reads only what the rows carry, and the
 * messages, pages and storage know nothing of it. Positions here count in reading order, 0 being the oldest.
 *
 * <p>A grid is a stack of lines of two or three pictures, and each line is one row of the list. So the reader's
 * place, paging and jumping go on naming a row by a message in it. A line the reader has on screen keeps its
 * pictures where they are while the chat changes around it. An implementation choice.
 */
final class PhotoRuns {
    /** Pictures further apart than this are not one bubble. */
    static final long JOIN_MS = 2 * 60 * 1000;
    /** A grid shows at most this many; the last of them says how many more there are. */
    static final int SHOWN = 9;

    /** One row of the list: one message, or one line of a grid. */
    static final class Line {
        /** The messages with a place of their own, oldest first, and those behind the last one's "+N". */
        final String[] ids, hidden;
        /** 0 for an ordinary row; else how many pictures fit side by side. */
        final int columns;
        /** The column of each of {@link #ids}. */
        final int[] slots;
        /** The reading position of the first message. */
        int from;
        /** Whether this line starts or ends its bubble. */
        boolean top, bottom;
        /** The number of the first picture in its bubble, from 1, and how many the bubble holds. */
        int number, of;

        Line(String[] ids, int columns, int[] slots, String[] hidden, int from) {
            this.ids = ids;
            this.columns = columns;
            this.slots = slots;
            this.hidden = hidden;
            this.from = from;
        }

        int size() { return ids.length + hidden.length; }
    }

    /** A view a picture is decoded into for a square tile, whose size is the widest box asked for. */
    interface Cell {}

    private PhotoRuns() {}

    /** Whether the next message is in the same bubble as this one, as far as sender and time go. */
    static boolean joins(NativeInbox.Message earlier, NativeInbox.Message later) {
        return earlier.senderId.equals(later.senderId) && earlier.threadId.equals(later.threadId)
                && Math.abs(later.timestampMs - earlier.timestampMs) < JOIN_MS;
    }

    /** How many pictures each line of a fresh grid holds: threes, after twos for what is left over. */
    static int[] lines(int count) {
        if (count <= 3) return new int[] {count};
        int twos = count % 3 == 0 ? 0 : count % 3 == 2 ? 1 : 2;
        int[] sizes = new int[twos + (count - 2 * twos) / 3];
        for (int i = 0; i < sizes.length; i++) sizes[i] = i < twos ? 2 : 3;
        return sizes;
    }

    /**
     * The rows of this history.
     *
     * @param newestFirst the messages as the pages hold them
     * @param picture     whether a message may be a tile
     * @param before      the rows shown until now, empty for a chat just opened
     * @param held        messages whose rows keep their shape: the ones on screen
     * @param wanted      messages that may not be behind a "+N": jumped to, or the one a window opened on
     */
    static List<Line> arrange(List<NativeInbox.Message> newestFirst, Predicate<NativeInbox.Message> picture,
            List<Line> before, Set<String> held, Set<String> wanted) {
        return arrange(newestFirst, picture, before, held, wanted, null);
    }

    /** The first unread tile starts a fresh grid so that its divider cannot be hidden by a stack. */
    static List<Line> arrange(List<NativeInbox.Message> newestFirst, Predicate<NativeInbox.Message> picture,
            List<Line> before, Set<String> held, Set<String> wanted, String firstUnread) {
        int count = newestFirst.size();
        Map<String, Integer> at = new HashMap<>();
        for (int i = 0; i < count; i++) at.put(newestFirst.get(count - 1 - i).id, i);
        Line[] starting = new Line[count];
        boolean[] taken = new boolean[count];
        for (Line line : before) keep(line, newestFirst, picture, held, wanted, at, starting, taken);
        for (int i = 0; i < count; ) {
            if (taken[i]) {
                i++;
                continue;
            }
            NativeInbox.Message message = message(newestFirst, i);
            int end = i + 1;
            if (picture.test(message)) {
                while (end < count && !taken[end] && picture.test(message(newestFirst, end))
                        && !message(newestFirst, end).id.equals(firstUnread)
                        && joins(message(newestFirst, end - 1), message(newestFirst, end))) end++;
            }
            fresh(newestFirst, i, end, wanted, starting);
            i = end;
        }
        List<Line> lines = new ArrayList<>();
        for (int i = 0; i < count; i += starting[i].size()) lines.add(starting[i]);
        bubbles(lines, newestFirst, firstUnread);
        return lines;
    }

    private static NativeInbox.Message message(List<NativeInbox.Message> newestFirst, int position) {
        return newestFirst.get(newestFirst.size() - 1 - position);
    }

    /**
     * What is left of a row the reader can see, in the places it had. A message unsent since stays in its
     * place, so that nothing beside it moves; one that is gone leaves its place empty.
     */
    private static void keep(Line line, List<NativeInbox.Message> newestFirst, Predicate<NativeInbox.Message> picture,
            Set<String> held, Set<String> wanted, Map<String, Integer> at, Line[] starting, boolean[] taken) {
        boolean seen = false;
        for (String id : line.ids) seen |= held.contains(id);
        for (String id : line.hidden) seen |= held.contains(id);
        if (!seen) return;
        if (line.columns == 0) {
            Integer position = at.get(line.ids[0]);
            if (position != null && picture.test(message(newestFirst, position))) {
                starting[position] = single(line.ids[0], position);
                taken[position] = true;
            }
            return;
        }
        // Something jumped to must come out from behind the "+N", which means laying its line out afresh.
        for (String id : line.hidden) if (wanted.contains(id)) return;
        for (int i = 0; i < line.ids.length; ) {
            Integer first = at.get(line.ids[i]);
            if (first == null || taken[first] || !stays(message(newestFirst, first), picture)) {
                i++;
                continue;
            }
            List<Integer> kept = new ArrayList<>();
            kept.add(i);
            int next = i + 1, position = first;
            for (; next < line.ids.length; next++) {
                Integer here = at.get(line.ids[next]);
                // One that is gone does not part its neighbours: the line stays one row.
                if (here == null) continue;
                if (here != position + 1 || taken[here] || !stays(message(newestFirst, here), picture)) break;
                position = here;
                kept.add(next);
            }
            List<String> behind = new ArrayList<>();
            // Only what still follows the last tile can stay behind it.
            if (next == line.ids.length) {
                for (String id : line.hidden) {
                    Integer follows = at.get(id);
                    if (follows == null) continue;
                    if (follows != position + 1 + behind.size() || taken[follows]
                            || !stays(message(newestFirst, follows), picture)) break;
                    behind.add(id);
                }
            }
            String[] ids = new String[kept.size()];
            int[] slots = new int[kept.size()];
            for (int k = 0; k < ids.length; k++) {
                ids[k] = line.ids[kept.get(k)];
                slots[k] = line.slots[kept.get(k)];
            }
            starting[first] = new Line(ids, line.columns, slots, behind.toArray(new String[0]), first);
            for (int p = first; p <= position + behind.size(); p++) taken[p] = true;
            i = next;
        }
    }

    private static boolean stays(NativeInbox.Message message, Predicate<NativeInbox.Message> picture) {
        return message.unsent || picture.test(message);
    }

    private static Line single(String id, int position) {
        return new Line(new String[] {id}, 0, new int[] {0}, new String[0], position);
    }

    /** The rows of the positions {@code from} to {@code end}: a run of pictures, or one other message. */
    private static void fresh(List<NativeInbox.Message> newestFirst, int from, int end, Set<String> wanted,
            Line[] starting) {
        int count = end - from;
        if (count == 1) {
            starting[from] = single(message(newestFirst, from).id, from);
            return;
        }
        // Only pictures with nothing of their own to show go behind a "+N".
        boolean capped = count > SHOWN;
        for (int i = from + SHOWN; capped && i < end; i++) {
            NativeInbox.Message hidden = message(newestFirst, i);
            capped = hidden.reactions == null && !hidden.pinned && !wanted.contains(hidden.id);
        }
        int position = from;
        for (int size : lines(capped ? SHOWN : count)) {
            String[] ids = new String[size];
            int[] slots = new int[size];
            for (int i = 0; i < size; i++) {
                ids[i] = message(newestFirst, position + i).id;
                slots[i] = i;
            }
            boolean last = capped && position + size == from + SHOWN;
            String[] hidden = new String[last ? end - from - SHOWN : 0];
            for (int i = 0; i < hidden.length; i++) hidden[i] = message(newestFirst, from + SHOWN + i).id;
            starting[position] = new Line(ids, size, slots, hidden, position);
            position += size + hidden.length;
        }
    }

    /** Marks where each bubble starts and ends, and numbers its pictures. */
    private static void bubbles(List<Line> lines, List<NativeInbox.Message> newestFirst, String firstUnread) {
        for (int start = 0; start < lines.size(); ) {
            Line first = lines.get(start);
            int end = start + 1, of = first.size();
            while (first.columns > 0 && end < lines.size() && lines.get(end).columns > 0
                    && !lines.get(end).ids[0].equals(firstUnread)
                    && joins(message(newestFirst, lines.get(end).from - 1),
                            message(newestFirst, lines.get(end).from))) {
                of += lines.get(end++).size();
            }
            int number = 1;
            for (int i = start; i < end; i++) {
                Line line = lines.get(i);
                line.top = i == start;
                line.bottom = i == end - 1;
                line.number = number;
                line.of = of;
                number += line.size();
            }
            start = end;
        }
    }

    /**
     * Lets go of the rows that newer messages grow, for a reader at the end: the list moves to what arrived
     * there anyway, so a picture and the one sent after it may share a line.
     *
     * @param newestMs when the newest message shown until now was sent
     */
    static Set<String> released(List<NativeInbox.Message> newestFirst, Predicate<NativeInbox.Message> picture,
            Set<String> held, long newestMs) {
        Set<String> left = new HashSet<>(held);
        for (int i = 0; i < newestFirst.size() && newestFirst.get(i).timestampMs > newestMs; i++) {
            NativeInbox.Message arrived = newestFirst.get(i);
            if (!picture.test(arrived)) continue;
            left.remove(arrived.id);
            NativeInbox.Message later = arrived;
            for (int j = i + 1; j < newestFirst.size(); j++) {
                NativeInbox.Message earlier = newestFirst.get(j);
                if (!stays(earlier, picture) || !joins(earlier, later)) break;
                left.remove(earlier.id);
                later = earlier;
            }
        }
        return left.isEmpty() ? Collections.emptySet() : left;
    }

    /**
     * The sample size a picture for a square tile is decoded at: the shorter side stays at least the tile's,
     * and the result is never larger than a row of its own would decode.
     */
    static int sample(int width, int height, int tile, int rowEdge) {
        int size = 1;
        while (tile > 0 && Math.min(width, height) / (size * 2) >= tile) size *= 2;
        while (Math.max(width, height) / size > rowEdge) size *= 2;
        return size;
    }
}
