package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * Decides which stored messages deserve a notification. Pure logic with no Android types.
 *
 * <p>The per-account cursor orders messages by timestamp and ID. A first sync skips history.
 * A restart can announce recent messages missed while the service was down.
 */
final class NotificationPlanner {
    static String preview(String body) {
        if (body == null || body.trim().isEmpty()) return "New message";
        if (body.length() <= 400) return body;
        int end = 0;
        for (int i = 0; i < 400 && end < body.length(); i++) end += Character.charCount(body.codePointAt(end));
        return end == body.length() ? body : body.substring(0, end) + "…";
    }

    /** A position in message order: timestamp, then the opaque ID. */
    static final class Cursor implements Comparable<Cursor> {
        final long timestampMs;
        final String id;

        Cursor(long timestampMs, String id) {
            this.timestampMs = timestampMs;
            this.id = id == null ? "" : id;
        }

        @Override public int compareTo(Cursor other) {
            if (timestampMs != other.timestampMs) return timestampMs < other.timestampMs ? -1 : 1;
            // SQLite BINARY sorts our UTF-8 IDs by scalar, while String.compareTo
            // would put supplementary characters before some BMP characters.
            for (int i = 0, j = 0; i < id.length() && j < other.id.length();) {
                int a = id.codePointAt(i), b = other.id.codePointAt(j);
                if (a != b) return Integer.compare(a, b);
                i += Character.charCount(a);
                j += Character.charCount(b);
            }
            return Integer.compare(id.length(), other.id.length());
        }

        @Override public boolean equals(Object other) {
            return other instanceof Cursor && compareTo((Cursor) other) == 0;
        }

        @Override public int hashCode() { return Long.hashCode(timestampMs) * 31 + id.hashCode(); }

        /** {@code timestamp:id}. The ID may itself contain colons. */
        String encode() { return timestampMs + ":" + id; }

        /** Null for anything that is not a value written by {@link #encode}. */
        static Cursor parse(String text) {
            if (text == null) return null;
            int colon = text.indexOf(':');
            if (colon <= 0) return null;
            try {
                long at = Long.parseLong(text.substring(0, colon));
                String id = text.substring(colon + 1);
                if (at < 0 || id.length() > 512 || id.getBytes(java.nio.charset.StandardCharsets.UTF_8).length > 512)
                    return null;
                for (int i=0; i<id.length();) {
                    int c = id.codePointAt(i);
                    if (Character.isISOControl(c) || c >= 0xd800 && c <= 0xdfff) return null;
                    i += Character.charCount(c);
                }
                return new Cursor(at, id);
            } catch (NumberFormatException e) {
                return null;
            }
        }
    }

    /** One stored message, with the names a notification shows. */
    static final class Notice {
        final String id, threadId, senderId, body;
        final long timestampMs;
        /** Conversation title and sender name; null when unknown. */
        final String title, senderName;

        /** When the sender's timer removes the message, 0 for never. */
        final long expiresMs;

        /** A group message that mentions this account or answers one of its messages. */
        final boolean forViewer;

        Notice(String id, String threadId, String senderId, String body, long timestampMs, String title,
                String senderName) {
            this(id, threadId, senderId, body, timestampMs, title, senderName, 0);
        }

        Notice(String id, String threadId, String senderId, String body, long timestampMs, String title,
                String senderName, long expiresMs) {
            this(id, threadId, senderId, body, timestampMs, title, senderName, expiresMs, false);
        }

        Notice(String id, String threadId, String senderId, String body, long timestampMs, String title,
                String senderName, long expiresMs, boolean forViewer) {
            this.expiresMs = expiresMs;
            this.forViewer = forViewer;
            this.id = id;
            this.threadId = threadId;
            this.senderId = senderId;
            this.body = body;
            this.timestampMs = timestampMs;
            this.title = title;
            this.senderName = senderName;
        }

        Cursor position() { return new Cursor(timestampMs, id); }
    }

    /** What to announce, oldest first, and the cursor to persist once it is announced (null: unchanged). */
    static final class Plan {
        final List<Notice> notices;
        final Cursor persist;

        Plan(List<Notice> notices, Cursor persist) {
            this.notices = Collections.unmodifiableList(notices);
            this.persist = persist;
        }

        /** One notification update per conversation, with its messages in chronological order. */
        Iterable<List<Notice>> conversations() {
            Map<String, List<Notice>> threads = new LinkedHashMap<>();
            for (Notice notice : notices)
                threads.computeIfAbsent(notice.threadId, ignored -> new ArrayList<>()).add(notice);
            return threads.values();
        }
    }

    /**
     * What of a chat's new messages may be announced. A muted chat says nothing, except, where the
     * person asked for it, the messages that mention them or answer them.
     */
    static List<Notice> audible(List<Notice> conversation, boolean muted, boolean mentionsWanted) {
        if (!muted) return conversation;
        List<Notice> found = new ArrayList<>();
        if (mentionsWanted) for (Notice notice : conversation) if (notice.forViewer) found.add(notice);
        return found;
    }

    private static final Comparator<Notice> OLDEST_FIRST = (a, b) -> a.position().compareTo(b.position());

    /** How far back a restart looks for messages that came in while the service was down. */
    static final long CATCH_UP_MS = 24L * 60 * 60 * 1000;

    private final String account;
    private Cursor cursor;

    /**
     * With no persisted cursor (the first run after sign-in) only messages from {@code startedAtMs} on
     * are announced, so the history a first sync brings in stays quiet. With one, the planner picks up
     * where the last run stopped, at most {@link #CATCH_UP_MS} back: messages that arrived while the
     * phone was off or the service was dead come in with older timestamps and are still announced.
     *
     * @param account the signed-in account ID; its own messages are never announced
     * @param startedAtMs when the service started
     * @param persisted the last persisted cursor for this account, or null
     */
    NotificationPlanner(String account, long startedAtMs, Cursor persisted) {
        this.account = account;
        long floorMs = persisted == null ? startedAtMs : Math.max(0, startedAtMs - CATCH_UP_MS);
        Cursor floor = new Cursor(floorMs, "");
        cursor = persisted != null && persisted.compareTo(floor) > 0 ? persisted : floor;
    }

    /** Where to start the next query: only newer messages can matter. */
    Cursor queryCursor() { return cursor; }

    /**
     * Filters what a query found and moves the cursor past everything examined, so a message is
     * never announced twice, and a skipped one is never looked at again.
     */
    Plan plan(List<Notice> found) {
        List<Notice> sorted = new ArrayList<>(found);
        Collections.sort(sorted, OLDEST_FIRST);
        List<Notice> announce = new ArrayList<>();
        Set<String> seen = new HashSet<>();
        Cursor newest = cursor;
        for (Notice notice : sorted) {
            Cursor at = notice.position();
            if (at.compareTo(cursor) <= 0) continue;
            if (at.compareTo(newest) > 0) newest = at;
            if (account.equals(notice.senderId) || !seen.add(notice.id)) continue;
            announce.add(notice);
        }
        boolean moved = newest.compareTo(cursor) > 0;
        cursor = newest;
        return new Plan(announce, moved ? newest : null);
    }
}
