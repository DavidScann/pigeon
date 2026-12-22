package org.messengpui.nativeapp;

import java.time.Instant;
import java.time.LocalDate;
import java.time.ZoneId;

/**
 * Which form the time beside a chat in the list takes. No Android types, so a host test can drive it;
 * the caller formats each form for the device's locale and 12 or 24 hour setting.
 *
 * <p>Implementation choice: the rule is not taken from a capture of Messenger.
 */
final class RowTime {
    enum Kind { NONE, TIME, WEEKDAY, MONTH_DAY, DATE }

    interface Formats { String format(Kind kind, long timestampMs); }

    private RowTime() {}

    /**
     * Today the time, the six days before it the short weekday, the rest of this year the month and
     * day, and otherwise the date with its year. A missing time shows nothing.
     */
    static Kind kind(long timestampMs, long nowMs, ZoneId zone) {
        if (timestampMs <= 0) return Kind.NONE;
        LocalDate day = day(timestampMs, zone), today = day(nowMs, zone);
        if (day.equals(today)) return Kind.TIME;
        if (day.isBefore(today) && day.isAfter(today.minusDays(7))) return Kind.WEEKDAY;
        return day.getYear() == today.getYear() ? Kind.MONTH_DAY : Kind.DATE;
    }

    static String text(long timestampMs, long nowMs, ZoneId zone, Formats formats) {
        Kind kind = kind(timestampMs, nowMs, zone);
        return kind == Kind.NONE ? "" : formats.format(kind, timestampMs);
    }

    /** How long until the forms can change: just past the next local midnight. */
    static long untilNextDay(long nowMs, ZoneId zone) {
        long next = day(nowMs, zone).plusDays(1).atStartOfDay(zone).toInstant().toEpochMilli();
        return Math.max(1, next - nowMs) + 1000;
    }

    private static LocalDate day(long ms, ZoneId zone) {
        return Instant.ofEpochMilli(ms).atZone(zone).toLocalDate();
    }
}
