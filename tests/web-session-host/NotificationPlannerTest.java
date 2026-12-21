package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import org.messengpui.nativeapp.NotificationPlanner.Cursor;
import org.messengpui.nativeapp.NotificationPlanner.Notice;
import org.messengpui.nativeapp.NotificationPlanner.Plan;

/** What gets announced, and never twice. Synthetic IDs and text only. */
public final class NotificationPlannerTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static Notice notice(String id, String sender, long at) {
        return new Notice(id, "t1", sender, "text " + id, at, "Team", "Name " + sender);
    }

    private static List<String> ids(Plan plan) {
        List<String> ids = new ArrayList<>();
        for (Notice n : plan.notices) ids.add(n.id);
        return ids;
    }

    public static void main(String[] args) {
        // Announces other people's messages after the service start, oldest first.
        NotificationPlanner p = new NotificationPlanner("100", 1_000, null);
        check(p.queryCursor().equals(new Cursor(1_000, "")), "query starts at the service start");
        Plan plan = p.plan(Arrays.asList(notice("c", "200", 1_300), notice("a", "200", 1_100), notice("b", "300", 1_200)));
        check(ids(plan).equals(Arrays.asList("a", "b", "c")), "oldest first");
        check(plan.persist.equals(new Cursor(1_300, "c")), "cursor is the newest examined");
        check(p.queryCursor().equals(plan.persist), "next query starts at the cursor");

        // The same messages again, a repeat in one batch and an equal-timestamp lower ID are not news.
        check(p.plan(Arrays.asList(notice("a", "200", 1_100), notice("c", "200", 1_300))).notices.isEmpty(), "no repeat");
        check(p.plan(Arrays.asList(notice("a2", "200", 1_300))).notices.isEmpty(), "lower ID at the same time is not newer");
        check(p.plan(new ArrayList<Notice>()).persist == null, "nothing found leaves the cursor");
        Plan twice = p.plan(Arrays.asList(notice("d", "200", 1_400), notice("d", "200", 1_400)));
        check(ids(twice).equals(Arrays.asList("d")), "duplicate in one batch announced once");
        check(p.plan(Arrays.asList(notice("c0", "200", 1_300))).notices.isEmpty(), "same time, lower ID than c");
        check(ids(p.plan(Arrays.asList(notice("e", "200", 1_400)))).equals(Arrays.asList("e")), "same time, higher ID is news");

        // Own messages are never announced, but they do not hold the cursor back.
        NotificationPlanner own = new NotificationPlanner("100", 1_000, null);
        Plan mine = own.plan(Arrays.asList(notice("m1", "100", 1_500), notice("m2", "200", 1_400)));
        check(ids(mine).equals(Arrays.asList("m2")), "own message skipped");
        check(mine.persist.equals(new Cursor(1_500, "m1")), "cursor moves past the own message");
        check(own.plan(Arrays.asList(notice("m2", "200", 1_400))).notices.isEmpty(), "and the earlier one is not repeated");

        // History arriving at connect is older than the start and is skipped.
        NotificationPlanner history = new NotificationPlanner("100", 5_000, null);
        Plan old = history.plan(Arrays.asList(notice("h1", "200", 4_999), notice("h2", "200", 100)));
        check(old.notices.isEmpty(), "older than the start is not announced");
        check(old.persist == null, "and does not move a cursor that is already past it");
        check(ids(history.plan(Arrays.asList(notice("n1", "200", 5_000)))).equals(Arrays.asList("n1")), "at the start counts");

        // A clock rollback must not replay messages that were already announced.
        NotificationPlanner resumed = new NotificationPlanner("100", 2_000, new Cursor(9_000, "x"));
        check(resumed.queryCursor().equals(new Cursor(9_000, "x")), "persisted cursor ahead of the start");
        check(resumed.plan(Arrays.asList(notice("y", "200", 8_000))).notices.isEmpty(), "already notified before the restart");
        check(ids(resumed.plan(Arrays.asList(notice("z", "200", 9_001)))).equals(Arrays.asList("z")), "newer than the persisted cursor");

        // A quiet first session saves its initial position even if it has no rows to announce.
        long hour = 3_600_000L, start = 1_800_000_000_000L;
        NotificationPlanner quiet = new NotificationPlanner("100", start - 2 * hour, null);
        Cursor saved = Cursor.parse(quiet.queryCursor().encode());
        NotificationPlanner restart = new NotificationPlanner("100", start, saved);
        check(restart.queryCursor().equals(saved), "resume a quiet session");
        Plan caughtUp = restart.plan(Arrays.asList(notice("before", "200", start - 3 * hour),
                notice("live", "200", start + 1), notice("mine", "100", start - 1),
                new Notice("other", "t2", "300", "synthetic", start - 2, null, null),
                notice("missed", "200", start - hour)));
        check(ids(caughtUp).equals(Arrays.asList("missed", "other", "live")), "catch up across downtime");
        List<List<Notice>> groups = new ArrayList<>();
        caughtUp.conversations().forEach(groups::add);
        check(groups.size() == 2 && groups.get(0).size() == 2 && groups.get(1).size() == 1,
                "one update per conversation");
        check(groups.get(0).get(0).id.equals("missed") && groups.get(0).get(1).id.equals("live")
                && groups.get(1).get(0).id.equals("other"), "grouped messages keep their order");
        NotificationPlanner again = new NotificationPlanner("100", start + hour, Cursor.parse(caughtUp.persist.encode()));
        check(again.plan(caughtUp.notices).notices.isEmpty(), "a second restart does not replay the batch");
        check(ids(again.plan(Arrays.asList(notice("more", "200", start + 1)))).equals(Arrays.asList("more")),
                "resume within a timestamp using the message ID");

        long cutoff = start - 24 * hour;
        NotificationPlanner stale = new NotificationPlanner("100", start, new Cursor(start - 72 * hour, "x"));
        check(stale.queryCursor().equals(new Cursor(cutoff, "")), "query bounded to the last day");
        check(ids(stale.plan(Arrays.asList(notice("old", "200", cutoff - 1), notice("edge", "200", cutoff))))
                .equals(Arrays.asList("edge")), "include the cutoff exactly");
        NotificationPlanner boundary = new NotificationPlanner("100", start, new Cursor(cutoff, "edge"));
        check(boundary.queryCursor().equals(new Cursor(cutoff, "edge")), "preserve the ID at the cutoff");

        // Cursor text round trip, including IDs with colons, and rejection of damaged values.
        Cursor odd = new Cursor(42, "mid.$a:b:c");
        check(Cursor.parse(odd.encode()).equals(odd), "round trip");
        check(Cursor.parse("7:").equals(new Cursor(7, "")), "empty ID");
        for (String bad : new String[] { null, "", "x", ":id", "-1:id", "abc:id", "12" })
            check(Cursor.parse(bad) == null, "rejects [" + bad + "]");
        check(new Cursor(1, "b").compareTo(new Cursor(2, "a")) < 0 && new Cursor(2, "a").compareTo(new Cursor(2, "b")) < 0, "order");
        check(new Cursor(10, "🍎").compareTo(new Cursor(10, "\ue000")) > 0, "same tie break as SQLite UTF-8");
        check(new Cursor(10, "🍎").compareTo(new Cursor(10, "🍎x")) < 0, "prefix order");
        String longPreview = new String(new char[399]).replace('\0','a') + "🍎";
        check(NotificationPlanner.preview(longPreview).equals(longPreview), "preview keeps complete supplementary characters");
        check(NotificationPlanner.preview(longPreview + "x").equals(longPreview + "…"), "preview never cuts a surrogate pair");
        check(NotificationPlanner.preview("  ").equals("New message"), "blank fallback");
        for (String id : new String[]{"\u0000", "bad\n", "\ud800", "\udc00", new String(new char[129]).replace("\0","🍎")})
            check(Cursor.parse("10:"+id)==null,"a malformed persisted ID cannot stall notification reads");

        System.out.println("NotificationPlannerTest: " + checks + " checks passed");
    }
}
