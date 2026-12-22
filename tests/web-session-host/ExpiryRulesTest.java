package org.messengpui.nativeapp;

import java.util.Arrays;
import org.messengpui.nativeapp.NotificationPlanner.Notice;

public final class ExpiryRulesTest {
    private static void check(boolean passed, String what) {
        if (!passed) throw new AssertionError(what);
    }

    private static String line(long seconds, boolean afterRead) {
        return ExpiryRules.line(seconds << 1 | (afterRead ? 1 : 0));
    }

    public static void main(String[] args) {
        // What a sweep answers.
        check(ExpiryRules.removed(50L << 1 | 1) && !ExpiryRules.removed(50L << 1) && !ExpiryRules.removed(-1),
                "removed");
        check(ExpiryRules.next(50L << 1 | 1, 9) == 50 && ExpiryRules.next(-1, 9) == 9 && ExpiryRules.next(0, 9) == 0,
                "next");
        // One timer: none without a deadline, the deadline otherwise, never a tight loop.
        check(ExpiryRules.delayMs(0, 100, false) == -1, "no deadline, no timer");
        check(ExpiryRules.delayMs(0, 100, true) == -1, "nothing known to retry for");
        check(ExpiryRules.delayMs(60_100, 100, false) == 60_000, "until the deadline");
        check(ExpiryRules.delayMs(100, 5_000, false) == ExpiryRules.SOONEST_MS, "already due");
        check(ExpiryRules.delayMs(100, 5_000, true) == ExpiryRules.RETRY_MS, "failed sweep");
        check(ExpiryRules.notificationMs(5_000, 1_000) == 4_000 + ExpiryRules.NOTIFICATION_GRACE_MS, "timeout");
        check(ExpiryRules.notificationMs(5_000, 9_000) == ExpiryRules.NOTIFICATION_GRACE_MS, "late timeout");

        String tail = " · Ones you send from this app stay";
        check(ExpiryRules.line(-1) == null && line(0, false) == null, "off says nothing");
        check(("Messages disappear after 24 hours" + tail).equals(line(86_400, false)), "a day");
        check(("Messages disappear after 7 days" + tail).equals(line(604_800, false)), "a week");
        check(("Messages disappear after 1 hour" + tail).equals(line(3_600, false)), "an hour");
        check(("Messages disappear after 5 minutes" + tail).equals(line(300, false)), "minutes");
        check(("Messages disappear after 90 seconds" + tail).equals(line(90, false)), "seconds");
        check(("Messages disappear after being seen" + tail).equals(line(300, true)), "seen once");

        // A notification times out with its earliest line, also when previews are hidden.
        Notice kept = new Notice("a", "t", "other", "synthetic", 1, null, null);
        Notice later = new Notice("b", "t", "other", "synthetic", 2, null, null, 9_000);
        Notice sooner = new Notice("c", "t", "other", "synthetic", 3, null, null, 7_000);
        for (boolean previews : new boolean[] {true, false}) {
            check(NoticeContent.of(Arrays.asList(kept), null, "me", previews).expiresMs == 0, "no timer");
            check(NoticeContent.of(Arrays.asList(kept, later, sooner), null, "me", previews).expiresMs == 7_000,
                    "earliest line");
        }
        check(ActiveNotices.privateLines(Arrays.asList(later)).get(0).expiresMs == 9_000, "private lines keep it");
        System.out.println("PASS disappearing message rules");
    }
}
