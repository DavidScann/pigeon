package org.messengpui.nativeapp;

import java.time.ZoneId;
import java.time.ZonedDateTime;

/** Which form a chat row's time takes, and when that next changes. */
public final class RowTimeTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static long at(String zone, int year, int month, int day, int hour, int minute) {
        return ZonedDateTime.of(year, month, day, hour, minute, 0, 0, ZoneId.of(zone)).toInstant().toEpochMilli();
    }

    private static RowTime.Kind kind(long then, long now) { return RowTime.kind(then, now, ZoneId.of("UTC")); }

    private static long utc(int year, int month, int day, int hour, int minute) {
        return at("UTC", year, month, day, hour, minute);
    }

    public static void main(String[] args) {
        long now = utc(2026, 12, 23, 9, 30);
        check(kind(utc(2026, 12, 23, 0, 0), now) == RowTime.Kind.TIME, "midnight today");
        check(kind(utc(2026, 12, 23, 23, 59), now) == RowTime.Kind.TIME, "later today");
        check(kind(utc(2026, 12, 22, 23, 59), now) == RowTime.Kind.WEEKDAY, "yesterday");
        check(kind(utc(2026, 12, 17, 0, 0), now) == RowTime.Kind.WEEKDAY, "six days ago");
        check(kind(utc(2026, 12, 16, 23, 59), now) == RowTime.Kind.MONTH_DAY, "a week ago");
        check(kind(utc(2026, 1, 1, 0, 0), now) == RowTime.Kind.MONTH_DAY, "the start of the year");
        check(kind(utc(2025, 12, 31, 23, 59), now) == RowTime.Kind.DATE, "last year");
        check(kind(utc(2025, 12, 30, 12, 0), utc(2026, 1, 2, 12, 0)) == RowTime.Kind.WEEKDAY,
                "the weekday also across New Year");
        check(kind(utc(2025, 12, 26, 12, 0), utc(2026, 1, 2, 12, 0)) == RowTime.Kind.DATE, "a week before");
        check(kind(utc(2026, 12, 24, 0, 1), now) == RowTime.Kind.MONTH_DAY, "a clock ahead is not today");
        check(kind(0, now) == RowTime.Kind.NONE && kind(-1, now) == RowTime.Kind.NONE, "no time");
        check(RowTime.kind(utc(2026, 12, 22, 20, 0), now, ZoneId.of("Asia/Ho_Chi_Minh")) == RowTime.Kind.TIME,
                "the day is the zone's");

        StringBuilder asked = new StringBuilder();
        RowTime.Formats formats = (kind, ms) -> {
            asked.append(kind).append(':').append(ms);
            return "shown";
        };
        long yesterday = utc(2026, 12, 22, 8, 0);
        check("shown".equals(RowTime.text(yesterday, now, ZoneId.of("UTC"), formats))
                && ("WEEKDAY:" + yesterday).equals(asked.toString()), "the form and the time are passed on");
        asked.setLength(0);
        check("".equals(RowTime.text(0, now, ZoneId.of("UTC"), formats)) && asked.length() == 0, "nothing to format");

        check(RowTime.untilNextDay(now, ZoneId.of("UTC")) == (14 * 60 + 30) * 60_000L + 1000, "to midnight");
        check(RowTime.untilNextDay(utc(2026, 12, 23, 23, 59) + 59_999, ZoneId.of("UTC")) == 1001, "just before it");
        // The clocks go forward in London on 29 March 2026, so that day has 23 hours.
        check(RowTime.untilNextDay(at("Europe/London", 2026, 3, 29, 0, 0), ZoneId.of("Europe/London"))
                == 23 * 3_600_000L + 1000, "a short day");
        System.out.println("RowTimeTest: " + checks + " checks passed");
    }
}
