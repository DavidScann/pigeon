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
 * <p>The per-account cursor follows the order in which messages are saved. A first sync skips history.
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

    /**
     * What was looked at: the row last saved, and the time before which a message is history. Rows are numbered as
     * they are saved, so a message that comes late, or behind one with a later time, is still new.
     */
    static final class Cursor {
        final long row, sinceMs;

        Cursor(long row, long sinceMs) {
            this.row = row;
            this.sinceMs = sinceMs;
        }

        @Override public boolean equals(Object other) {
            return other instanceof Cursor && ((Cursor) other).row == row && ((Cursor) other).sinceMs == sinceMs;
        }

        @Override public int hashCode() { return Long.hashCode(row) * 31 + Long.hashCode(sinceMs); }

        String encode() { return "row:" + row + ":" + sinceMs; }

        /**
         * Null for anything that is not a value written by {@link #encode}, or by earlier versions as
         * {@code timestamp:id}. From one of those all rows are looked at once, for messages after that time.
         */
        static Cursor parse(String text) {
            if (text == null) return null;
            try {
                if (text.startsWith("row:")) {
                    int colon = text.indexOf(':', 4);
                    if (colon < 0) return null;
                    long row = Long.parseLong(text.substring(4, colon)), since = Long.parseLong(text.substring(colon + 1));
                    return row < 0 || since < 0 ? null : new Cursor(row, since);
                }
                int colon = text.indexOf(':');
                if (colon <= 0) return null;
                long at = Long.parseLong(text.substring(0, colon));
                return at < 0 || at == Long.MAX_VALUE ? null : new Cursor(0, at + 1);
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

    static final Comparator<Notice> OLDEST_FIRST = 
            Comparator.<Notice>comparingLong(notice -> notice.timestampMs).thenComparing(notice -> notice.id);

    /** How far back a restart looks for messages that came in while the service was down. */
    static final long CATCH_UP_MS = 24L * 60 * 60 * 1000;

    private final String account;
    private Cursor cursor;

    /**
     * With no persisted cursor (the first run after sign-in) only messages from {@code startedAtMs} on
     * are announced, so the history a first sync brings in stays quiet. With one, the planner picks up
     * where the last run stopped: what came in while the phone was off or the service was dead is still
     * announced, unless it is older than {@link #CATCH_UP_MS}.
     *
     * @param account the signed-in account ID; its own messages are never announced
     * @param startedAtMs when the service started
     * @param persisted the last persisted cursor for this account, or null
     */
    NotificationPlanner(String account, long startedAtMs, Cursor persisted) {
        this.account = account;
        cursor = persisted == null ? new Cursor(0, startedAtMs) : persisted;
    }

    Cursor cursor() { return cursor; }

    /** Messages from before this are history, whenever they are saved. */
    long sinceMs(long now) { return Math.max(cursor.sinceMs, now - CATCH_UP_MS); }

    /**
     * Filters what a look found and moves the cursor to {@code head}, the row it reached, so a message is
     * never announced twice, and a skipped one is never looked at again.
     */
    Plan plan(List<Notice> found, long head) {
        List<Notice> sorted = new ArrayList<>(found);
        Collections.sort(sorted, OLDEST_FIRST);
        List<Notice> announce = new ArrayList<>();
        Set<String> seen = new HashSet<>();
        for (Notice notice : sorted)
            if (!account.equals(notice.senderId) && seen.add(notice.id)) announce.add(notice);
        boolean moved = head != cursor.row;
        cursor = new Cursor(head, cursor.sinceMs);
        return new Plan(announce, moved ? cursor : null);
    }
}
