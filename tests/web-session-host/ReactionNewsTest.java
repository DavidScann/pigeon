package org.messengpui.nativeapp;

import java.util.Arrays;
import java.util.Collections;
import java.util.List;

/** That a reaction is announced once, and never one from before the service started or long ago. */
public final class ReactionNewsTest {
    private static int checks;

    private static void check(boolean passed, String label) {
        if (!passed) throw new AssertionError(label);
        ++checks;
    }

    private static final long STARTED = 100_000_000L;

    private static ReactionNews.Row row(long seq, long atMs) {
        return new ReactionNews.Row(seq, "m", "t", "200", "x", atMs, NativeInbox.KIND_TEXT, "Title", "Name");
    }

    private static List<ReactionNews.Row> look(ReactionNews news, long head, long now, ReactionNews.Row... rows) {
        return news.fresh(head, Arrays.asList(rows), now);
    }

    public static void main(String[] args) {
        ReactionNews news = new ReactionNews(STARTED);
        long now = STARTED + 60_000;
        check(news.after() == -1, "the first look asks for none");
        check(look(news, 5, now, row(5, now)).isEmpty() && news.after() == 5,
                "and announces none, even ones it was handed");
        ReactionNews.Row first = row(6, now);
        check(look(news, 6, now, first).equals(Collections.singletonList(first)), "a new one is told");
        check(look(news, 6, now, first).isEmpty(), "and only once");
        check(look(news, 7, now, row(7, STARTED - 1)).isEmpty() && news.after() == 7,
                "one from before the start is not, and is not looked at again");
        check(look(news, 8, now, row(8, STARTED)).size() == 1, "one from the start on is");
        long later = STARTED + ReactionNews.MAX_AGE_MS + 5_000;
        check(news.since(later) == later - ReactionNews.MAX_AGE_MS && news.since(now) == STARTED, "the age bound");
        check(look(news, 10, later, row(9, later - ReactionNews.MAX_AGE_MS - 1),
                row(10, later - ReactionNews.MAX_AGE_MS)).size() == 1, "an old one a sync brings in is not told");
        check(look(news, 3, later).isEmpty() && news.after() == 10, "the number never goes back");
        news.forget();
        check(news.after() == -1 && look(news, 12, later, row(12, later)).isEmpty() && news.after() == 12,
                "after hidden names, what came meanwhile stays untold");
        check(new ReactionNews(STARTED).after() == -1, "and nothing is carried over a restart");

        NotificationPlanner.Notice notice = row(1, 42).notice();
        check(notice.id.equals("reaction:m:200") && notice.threadId.equals("t") && notice.senderId.equals("200")
                && notice.timestampMs == 42 && "Name".equals(notice.senderName) && "Title".equals(notice.title),
                "the line stands for one person's reaction to one message");
        check("Reacted x to your message".equals(notice.body), "reference wording");
        int[] kinds = {NativeInbox.KIND_IMAGE, NativeInbox.KIND_VIDEO, NativeInbox.KIND_GIF, NativeInbox.KIND_VOICE, NativeInbox.KIND_AUDIO,
                NativeInbox.KIND_DOCUMENT, NativeInbox.KIND_STICKER, NativeInbox.KIND_LOCATION};
        String[] words = {"photo", "video", "GIF", "audio", "audio", "file", "sticker", "message"};
        for (int i = 0; i < kinds.length; i++)
            check(ReactionNews.words("x", kinds[i]).equals("Reacted x to your " + words[i]), words[i]);
        System.out.println("ReactionNewsTest passed " + checks + " checks");
    }
}
