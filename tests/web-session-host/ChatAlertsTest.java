package org.messengpui.nativeapp;

/** Test the same local message-mute policy the service and inbox read. */
public final class ChatAlertsTest {
    private static int checks;
    private static void check(boolean ok) { if (!ok) throw new AssertionError("alert preference " + checks); ++checks; }
    private static NotificationPlanner.Notice line(String id, boolean forViewer) {
        return new NotificationPlanner.Notice(id, "t", "200", "body", 1, "Title", "Name", 0, forViewer);
    }

    private static void audible() {
        NotificationPlanner.Notice plain = line("a", false), mine = line("b", true);
        java.util.List<NotificationPlanner.Notice> both = java.util.Arrays.asList(plain, mine);
        check(NotificationPlanner.audible(both, false, false) == both && NotificationPlanner.audible(both, false, true) == both);
        check(NotificationPlanner.audible(both, true, false).isEmpty());
        check(NotificationPlanner.audible(both, true, true).equals(java.util.Collections.singletonList(mine)));
        ActiveNotices current = new ActiveNotices();
        current.switchOwner("100");
        current.append("t", java.util.Collections.singletonList(mine), false);
        check(current.onlyForViewer("t") && !current.onlyForViewer("absent"));
        check(ActiveNotices.privateLines(both).get(1).forViewer && !ActiveNotices.privateLines(both).get(0).forViewer);
        // An edit that takes the mention out is a change to what a muted chat may show.
        ActiveNotices.Update edited = current.snapshot(java.util.Collections.singleton("t"))
                .reconcile(java.util.Collections.singletonList(line("b", false))).get(0);
        check(current.apply(edited) && !current.onlyForViewer("t"));
        current.append("t", java.util.Collections.singletonList(mine), true);
        check(current.onlyForViewer("t"));
        current.react(1, new NotificationPlanner.Notice("reaction:x", "t", "200", "r", 2, "Title", "Name"));
        check(!current.onlyForViewer("t"));
        current.append("t", java.util.Arrays.asList(line("c", false)), true);
        check(!current.onlyForViewer("t"));
    }

    public static void main(String[] args) {
        long now = 1_800_000_000_000L;
        check(!ChatAlerts.silent(0, now));
        check(ChatAlerts.LABELS.length == ChatAlerts.DURATIONS.length);
        for (long delay : ChatAlerts.DURATIONS) {
            long end = ChatAlerts.until(now,delay);
            check(ChatAlerts.silent(end,now));
            check(ChatAlerts.silent(end,end-1));
            check(ChatAlerts.silent(end,end)==(delay==ChatAlerts.ALWAYS));
        }
        check(ChatAlerts.until(now,0)==0 && ChatAlerts.until(now,-10)==0);
        check(ChatAlerts.until(now,Long.MAX_VALUE-1)==Long.MAX_VALUE);
        check(!ChatAlerts.file("7").equals(ChatAlerts.file("8")));
        check(!ChatAlerts.key("one").equals(ChatAlerts.key("two")));
        check(ChatAlerts.key("../thread").matches("mute\\.[a-f0-9]{64}"));
        check(ChatAlerts.mentionKey("../thread").matches("mention\\.[a-f0-9]{64}")
                && !ChatAlerts.mentionKey("one").equals(ChatAlerts.mentionKey("two")));
        audible();
        for (String invalid : new String[]{"", "bad", "../7", " 8 ", null}) {
            try { ChatAlerts.file(invalid); throw new AssertionError("invalid owner"); }
            catch (IllegalArgumentException expected) { checks++; }
        }
        System.out.println("ChatAlertsTest passed " + checks + " checks");
    }
}
