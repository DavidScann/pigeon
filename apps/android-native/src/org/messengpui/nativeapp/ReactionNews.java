package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;
import org.messengpui.nativeapp.NotificationPlanner.Notice;

/**
 * Which saved reactions to the person's own messages are announced. No Android types.
 *
 * <p>The store numbers a reaction only when it changes what is saved, so one read again has no new
 * number. That leaves a reaction stored for the first time although it is old, as a first sync or a
 * reconnect brings in. Those are left out by their time: nothing from before this service started,
 * nothing older than {@link #MAX_AGE_MS}. The first look after a start announces nothing at all, and
 * nothing is carried over a restart. Both times come from different clocks, so a phone far ahead of
 * the server announces none, which is the side to err on.
 *
 * <p>Implementation choice: the wording is the reference app's; the age bound is not.
 */
final class ReactionNews {
    /** How the line about a reaction is identified, apart from any message ID. */
    static final String ID_PREFIX = "reaction:";
    static final long MAX_AGE_MS = 10 * 60_000L;

    /** One reaction the store numbered. */
    static final class Row {
        final long seq, atMs;
        final String messageId, threadId, senderId, emoji, title, senderName;
        final int kind;

        Row(long seq, String messageId, String threadId, String senderId, String emoji, long atMs, int kind,
                String title, String senderName) {
            this.seq = seq;
            this.messageId = messageId;
            this.threadId = threadId;
            this.senderId = senderId;
            this.emoji = emoji;
            this.atMs = atMs;
            this.kind = kind;
            this.title = title;
            this.senderName = senderName;
        }

        /** The notification line. One person's reaction to one message is one line, however it changes. */
        Notice notice() {
            return new Notice(ID_PREFIX + messageId + ":" + senderId, threadId, senderId, words(emoji, kind),
                    atMs, title, senderName);
        }
    }

    private final long startedAtMs;
    /** The highest number looked at, or -1 before the first look. */
    private long after = -1;

    ReactionNews(long startedAtMs) { this.startedAtMs = startedAtMs; }

    long after() { return after; }

    long since(long now) { return Math.max(startedAtMs, now - MAX_AGE_MS); }

    /** Looks again from the start, as after names were hidden: what came meanwhile is not told. */
    void forget() { after = -1; }

    /**
     * @param head the highest number the store holds
     * @param rows what it saved after {@link #after}, oldest first
     * @return the rows to announce, each only ever once
     */
    List<Row> fresh(long head, List<Row> rows, long now) {
        List<Row> found = new ArrayList<>();
        if (after >= 0)
            for (Row row : rows)
                if (row.seq > after && row.atMs >= since(now)) found.add(row);
        after = Math.max(after, head);
        return found;
    }

    static String words(String emoji, int kind) {
        return "Reacted " + emoji + " to your " + what(kind);
    }

    private static String what(int kind) {
        switch (kind) {
            case NativeInbox.KIND_IMAGE: return "photo";
            case NativeInbox.KIND_VIDEO: return "video";
            case NativeInbox.KIND_GIF: return "GIF";
            case NativeInbox.KIND_VOICE:
            case NativeInbox.KIND_AUDIO: return "audio";
            case NativeInbox.KIND_DOCUMENT: return "file";
            case NativeInbox.KIND_STICKER: return "sticker";
            default: return "message";
        }
    }
}
