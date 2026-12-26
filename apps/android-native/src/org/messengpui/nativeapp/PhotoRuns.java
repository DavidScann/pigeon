package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;
import java.util.function.Predicate;

/**
 * Which messages of a history share a row: the pictures that were sent together, as in Messenger. Pure: it reads
 * only what the rows carry, and the messages, pages and storage know nothing of it. Positions here count in
 * reading order, 0 being the oldest.
 *
 * <p>A set is one row of the list, whose place is named by any message in it. So the reader's place, paging and
 * jumping go on naming a row by a message.
 */
final class PhotoRuns {
    /**
     * Messages saved before their set was kept say nothing of it. Their sender stamped them all but at once,
     * which two sent one after the other never are.
     */
    static final long TOGETHER_MS = 100;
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

    /** Whether the next message was sent together with this one. */
    static boolean joins(NativeInbox.Message earlier, NativeInbox.Message later) {
        if (!earlier.senderId.equals(later.senderId) || !earlier.threadId.equals(later.threadId)) return false;
        return earlier.set != null || later.set != null ? earlier.set != null && earlier.set.equals(later.set)
                : Math.abs(later.timestampMs - earlier.timestampMs) < TOGETHER_MS;
    }

    /**
     * The rows of this history.
     *
     * @param newestFirst the messages as the pages hold them
     * @param picture     whether a message may be in a set
     * @param firstUnread starts a row of its own, so that its divider is never inside one; or null
     */
    static List<Line> arrange(List<NativeInbox.Message> newestFirst, Predicate<NativeInbox.Message> picture,
            String firstUnread) {
        List<Line> lines = new ArrayList<>();
        int count = newestFirst.size();
        for (int from = 0, end; from < count; from = end) {
            NativeInbox.Message last = newestFirst.get(count - 1 - from);
            List<NativeInbox.Message> together = new ArrayList<>(1);
            together.add(last);
            end = from + 1;
            if (picture.test(last)) {
                for (; end < count; end++) {
                    NativeInbox.Message next = newestFirst.get(count - 1 - end);
                    if (next.id.equals(firstUnread) || !joins(last, next) || !picture.test(next)) break;
                    together.add(last = next);
                }
            }
            // They are stamped alike, so the time does not order them.
            if (last.set != null) together.sort((a, b) -> Integer.compare(a.setIndex, b.setIndex));
            String[] ids = new String[together.size()];
            for (int i = 0; i < ids.length; i++) ids[i] = together.get(i).id;
            lines.add(new Line(ids, from));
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
