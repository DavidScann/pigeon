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
        // Announces other people's messages, oldest first, whatever order they were saved in.
        NotificationPlanner p = new NotificationPlanner("100", 1_000, null);
        check(p.cursor().equals(new Cursor(0, 1_000)) && p.sinceMs(2_000) == 1_000, "looks from the service start");
        Plan plan = p.plan(Arrays.asList(notice("c", "200", 1_300), notice("a", "200", 1_100), notice("b", "300", 1_200)), 9);
        check(ids(plan).equals(Arrays.asList("a", "b", "c")), "oldest first");
        check(plan.persist.equals(new Cursor(9, 1_000)) && p.cursor().equals(plan.persist), "goes on from the row it reached");

        // One saved later is new although its time is earlier or the same.
        check(ids(p.plan(Arrays.asList(notice("late", "200", 1_050), notice("same", "200", 1_300)), 11))
                .equals(Arrays.asList("late", "same")), "late messages are news");
        check(p.plan(new ArrayList<Notice>(), 11).persist == null, "nothing found leaves the cursor");
        check(p.plan(new ArrayList<Notice>(), 12).persist.row == 12, "rows that say nothing are passed");
        check(ids(p.plan(Arrays.asList(notice("d", "200", 1_400), notice("d", "200", 1_400)), 13)).equals(Arrays.asList("d")),
                "duplicate in one batch announced once");
        check(ids(p.plan(Arrays.asList(notice("m1", "100", 1_500), notice("m2", "200", 1_400)), 15)).equals(Arrays.asList("m2")),
                "own message skipped");

        // A restart goes on where the last run stopped, a day back at most.
        long hour = 3_600_000L, start = 1_800_000_000_000L;
        Cursor saved = Cursor.parse(new NotificationPlanner("100", start - 2 * hour, null).cursor().encode());
        NotificationPlanner restart = new NotificationPlanner("100", start, saved);
        check(restart.cursor().equals(saved) && restart.sinceMs(start) == start - 2 * hour, "resume a quiet session");
        check(restart.sinceMs(start + 100 * hour) == start + 76 * hour, "bounded to the last day");
        Plan caughtUp = restart.plan(Arrays.asList(notice("live", "200", start + 1), notice("mine", "100", start - 1),
                new Notice("other", "t2", "300", "synthetic", start - 2, null, null),
                notice("missed", "200", start - hour)), 4);
        check(ids(caughtUp).equals(Arrays.asList("missed", "other", "live")), "catch up across downtime");
        List<List<Notice>> groups = new ArrayList<>();
        caughtUp.conversations().forEach(groups::add);
        check(groups.size() == 2 && groups.get(0).size() == 2 && groups.get(1).size() == 1,
                "one update per conversation");
        check(groups.get(0).get(0).id.equals("missed") && groups.get(0).get(1).id.equals("live")
                && groups.get(1).get(0).id.equals("other"), "grouped messages keep their order");

        // Cursor text round trip, what earlier versions wrote, and rejection of damaged values.
        check(Cursor.parse(new Cursor(42, 7).encode()).equals(new Cursor(42, 7)), "round trip");
        check(Cursor.parse("42:mid.$a:b:c").equals(new Cursor(0, 43)), "an earlier version's place: after that time");
        for (String bad : new String[] { null, "", "x", ":id", "-1:id", "abc:id", "12", "row:", "row:1", "row:-1:2", "row:1:x" })
            check(Cursor.parse(bad) == null, "rejects [" + bad + "]");
        String longPreview = new String(new char[399]).replace('\0','a') + "🍎";
        check(NotificationPlanner.preview(longPreview).equals(longPreview), "preview keeps complete supplementary characters");
        check(NotificationPlanner.preview(longPreview + "x").equals(longPreview + "…"), "preview never cuts a surrogate pair");
        check(NotificationPlanner.preview("  ").equals("New message"), "blank fallback");

        System.out.println("NotificationPlannerTest: " + checks + " checks passed");
    }
}
