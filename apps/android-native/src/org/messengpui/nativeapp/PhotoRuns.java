package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;
import java.util.function.Predicate;

/**
 * Which messages of a history share a row: the pictures that were sent together, as in Messenger. The rule is
 * Rust's ({@link NativeRows}); the messages, pages and storage know nothing of it. Positions here count in
 * reading order, 0 being the oldest.
 *
 * <p>A set is one row of the list, whose place is named by any message in it. So the reader's place, paging and
 * jumping go on naming a row by a message.
 */
final class PhotoRuns {
    /** Up to this many lie side by side. More are a pile. */
    static final int SPREAD = 3;
    /** The pictures of a pile that can be seen. */
    static final int PILE = 4;

    /** One row of the list: one message, or one set of pictures. */
    static final class Line {
        /** The messages: of a set in the order they were picked. */
        final String[] ids;
        /** The reading position of the first message. */
        final int from;

        Line(String[] ids, int from) {
            this.ids = ids;
            this.from = from;
        }

        int size() { return ids.length; }

        boolean set() { return ids.length > 1; }
    }

    /** A view a picture is decoded into for a square tile, whose size is the widest box asked for. */
    interface Cell {}

    private PhotoRuns() {}

    /**
     * The rows of this history.
     *
     * @param newestFirst the messages as the pages hold them
     * @param picture     whether a message may be in a set
     * @param firstUnread starts a row of its own, so that its divider is never inside one; or null
     */
    static List<Line> arrange(List<NativeInbox.Message> newestFirst, Predicate<NativeInbox.Message> picture,
            String firstUnread) {
        int count = newestFirst.size(), starts = -1;
        String[] senders = new String[count], sets = new String[count];
        int[] places = new int[count];
        long[] times = new long[count];
        for (int at = 0; at < count; at++) {
            NativeInbox.Message one = newestFirst.get(count - 1 - at);
            if (one.id.equals(firstUnread)) starts = at;
            if (!picture.test(one)) continue;
            senders[at] = one.threadId + '\t' + one.senderId;
            sets[at] = one.set;
            places[at] = one.setIndex;
            times[at] = one.timestampMs;
        }
        List<Line> lines = new ArrayList<>(count);
        int[] rows = NativeRows.togetherNative(senders, sets, places, times, starts);
        for (int next = 0, from = 0; next < rows.length; ) {
            String[] ids = new String[rows[next++]];
            for (int i = 0; i < ids.length; i++) ids[i] = newestFirst.get(count - 1 - rows[next++]).id;
            lines.add(new Line(ids, from));
            from += ids.length;
        }
        return lines;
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
