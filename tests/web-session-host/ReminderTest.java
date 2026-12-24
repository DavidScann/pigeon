package org.messengpui.nativeapp;

import java.time.Instant;
import java.time.LocalDate;
import java.time.ZoneId;
import java.util.HashMap;
import java.util.Map;

public final class ReminderTest {
    private static int assertions;
    private static void check(boolean value, String text) {
        assertions++;
        if (!value) throw new AssertionError(text);
    }

    private static long instant(String utc) { return Instant.parse(utc).toEpochMilli(); }

    public static void main(String[] args) {
        ZoneId zone = ZoneId.of("America/Los_Angeles");
        long now = instant("2026-03-08T03:00:00Z"); // Saturday at 19:00, before the spring clock change.
        check(Reminder.nextHour(19, zone, now) == instant("2026-03-09T02:00:00Z"), "tomorrow's evening");
        check(Reminder.nextHour(9, zone, now) == instant("2026-03-08T16:00:00Z"), "tomorrow's morning");
        check(Reminder.nextHour(19, zone, now - 1) == now, "still today");
        check(Reminder.at(LocalDate.of(2026, 3, 8), 2, 25, zone, now) == 0, "nonexistent local time");
        check(Reminder.at(LocalDate.of(2026, 3, 7), 19, 0, zone, now) == 0, "must be in the future");
        long repeated = instant("2026-11-01T08:15:00Z");
        check(Reminder.at(LocalDate.of(2026, 11, 1), 1, 15, zone, repeated - 1) == repeated, "first occurrence");
        check(Reminder.at(LocalDate.of(2026, 11, 1), 1, 15, zone, repeated) == repeated + Reminder.HOUR,
                "second occurrence after clocks return");
        Reminder one = new Reminder("7", "7/中.8", "mid.💬", now);
        Reminder two = new Reminder("7", "7", "中.8/mid.💬", now + 1);
        Reminder copy = Reminder.read(one.key(), now);
        check(copy != null && one.key().equals(copy.key()) && copy.at == now, "opaque IDs round trip");
        check(!one.key().equals(two.key()) && !one.key().equals(new Reminder("8", one.thread, one.message, now).key()),
                "account, chat and message are all part of the identity");
        Map<String,Object> rows = new HashMap<>();
        rows.put(one.key(), one.at);
        rows.put(two.key(), two.at);
        rows.put("invalid", 1L);
        check(Reminder.next(rows) == now, "earliest valid alarm");
        rows.put(one.key(), now + 100);
        check(Reminder.next(rows) == now + 1, "editing recomputes the next alarm");
        rows.remove(two.key());
        check(Reminder.next(rows) == now + 100, "deleting a reminder leaves others alone");
        rows.remove(one.key());
        check(Reminder.next(rows) == 0, "last one deleted");
        for (String bad : new String[]{null, "", "abc", "4..", "5.X=.x", "0.YQ.", "x.YQ.Yg", "1.?.!"})
            check(Reminder.read(bad, now) == null, "malformed identity");
        check(Reminder.read(one.key(), "now") == null && Reminder.read(one.key(), -1L) == null, "bad time");
        NativeInbox.Message target = new NativeInbox.Message(one.message, one.thread, "8", "private text", 3);
        check(copy.matches(target) && !two.matches(target), "exact target");
        target.unsaved = true;
        check(!copy.matches(target), "unsaved hit");
        check(!copy.matches(new NativeInbox.Message(one.message, one.thread, "8", "", 3, NativeInbox.KIND_VIEW_ONCE)),
                "view-once");
        MessageActions.Facts f = new MessageActions.Facts();
        f.tools = f.reminders = true;
        check(MessageActions.available(f).contains(MessageActions.Action.REMIND), "available without sending");
        f.unsent = true;
        check(MessageActions.available(f).isEmpty(), "withdrawn");
        f.unsent = false;
        f.kind = NativeInbox.KIND_VIEW_ONCE;
        check(MessageActions.available(f).isEmpty(), "no view-once reminders");
        System.out.println("PASS " + assertions + " private reminder assertions.");
    }
}
