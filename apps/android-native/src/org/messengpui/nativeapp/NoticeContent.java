package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import org.messengpui.nativeapp.NotificationPlanner.Notice;

/** What one chat's notification says. No Android types, so a host test can check that a hidden
 * preview holds no name, message text or reply. */
final class NoticeContent {
    static final String SENDING = "Sending…",
            FAILED = "Not sent. Open the chat to send it.",
            KEPT = "Not sent. Saved as a draft in the chat.",
            UNKNOWN = "Not confirmed. Open the chat to check before sending again.",
            SEEN = "No new messages";

    static final class Line {
        /** Null for the person's own reply. */
        final String sender, text;
        final long atMs;
        Line(String sender, String text, long atMs) {
            this.sender = sender;
            this.text = text;
            this.atMs = atMs;
        }
    }

    final String title, text;
    final boolean hidden;
    /** Empty when hidden. */
    final List<Line> lines;
    final long atMs;
    /** The earliest moment a sender's timer removes one of the lines, 0 for none. */
    long expiresMs;

    private NoticeContent(String title, String text, boolean hidden, List<Line> lines, long atMs) {
        this.title = title;
        this.text = text;
        this.hidden = hidden;
        this.lines = Collections.unmodifiableList(lines);
        this.atMs = atMs;
    }

    /** What stays on a bubble's notification once its lines have been read or taken back: no message. */
    static NoticeContent seen(String title, long now) {
        String chat = first(title, "Messenger-rs");
        return new NoticeContent(chat, SEEN, false,
                new ArrayList<>(Collections.singletonList(new Line(chat, SEEN, now))), now);
    }

    /**
     * @param notices received lines and confirmed replies, oldest first
     * @param reply a reply on its way or not arrived, or null
     * @param owner the signed-in account, whose lines are the person's own
     */
    static NoticeContent of(List<Notice> notices, ActiveNotices.Reply reply, String owner, boolean previews) {
        NoticeContent content = written(notices, reply, owner, previews);
        for (Notice notice : notices)
            if (notice.expiresMs > 0 && (content.expiresMs == 0 || notice.expiresMs < content.expiresMs))
                content.expiresMs = notice.expiresMs;
        return content;
    }

    private static NoticeContent written(List<Notice> notices, ActiveNotices.Reply reply, String owner,
            boolean previews) {
        long atMs = reply != null ? reply.atMs : notices.isEmpty() ? 0 : notices.get(notices.size()-1).timestampMs;
        String status = reply == null ? null : status(reply.result);
        List<Line> lines = new ArrayList<>();
        if (!previews) return new NoticeContent("Messenger-rs", status == null ? "New message" : status, true, lines, atMs);
        Notice received = null;
        for (Notice notice : notices) {
            boolean own = notice.senderId.equals(owner);
            if (!own) received = notice;
            // The person's own words are kept whole; received ones are cut to the preview length.
            lines.add(new Line(own ? null : first(notice.senderName, notice.title, "Someone"),
                    own ? notice.body : NotificationPlanner.preview(notice.body), notice.timestampMs));
        }
        if (reply != null) {
            while (lines.size() >= ActiveNotices.LINES) lines.remove(0);
            lines.add(new Line(null, reply.text == null ? status : status + "\n" + reply.text, reply.atMs));
        }
        String title = received != null ? first(received.title, received.senderName, "Messenger-rs")
                : first(reply == null ? null : reply.title, "Messenger-rs");
        String text = title;
        if (!lines.isEmpty()) {
            Line last = lines.get(lines.size()-1);
            String sender = last.sender == null ? "You" : last.sender;
            text = reply != null || sender.equals(title) ? last.text : sender + ": " + last.text;
        }
        return new NoticeContent(title, text, false, lines, atMs);
    }

    private static String status(ReplyOutbox.Result result) {
        switch (result) {
            case SENDING: return SENDING;
            case UNKNOWN: return UNKNOWN;
            case KEPT: return KEPT;
            default: return FAILED;
        }
    }

    static String first(String... options) {
        for (String option : options) if (option != null && !option.trim().isEmpty()) return option.trim();
        return "";
    }
}
