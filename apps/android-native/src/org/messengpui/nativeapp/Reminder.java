package org.messengpui.nativeapp;

import java.nio.charset.StandardCharsets;
import java.time.Instant;
import java.time.LocalDate;
import java.time.LocalDateTime;
import java.time.ZoneId;
import java.time.ZoneOffset;
import java.util.Base64;
import java.util.Map;

/** A private reminder identifies a saved message. No message text or contact names are copied. */
final class Reminder {
    static final long HOUR = 3_600_000L;
    final String account, thread, message;
    final long at;

    Reminder(String account, String thread, String message, long at) {
        this.account = account;
        this.thread = thread;
        this.message = message;
        this.at = at;
    }

    private static String encode(String value) {
        return Base64.getUrlEncoder().withoutPadding().encodeToString(value.getBytes(StandardCharsets.UTF_8));
    }

    private static String decode(String value) {
        return new String(Base64.getUrlDecoder().decode(value), StandardCharsets.UTF_8);
    }

    String key() { return account + "." + encode(thread) + "." + encode(message); }

    static Reminder read(String key, Object value) {
        if (!(value instanceof Long) || (Long) value <= 0 || key == null || key.length() > 1500) return null;
        String[] parts = key.split("\\.", -1);
        if (parts.length != 3 || NativeSendSetting.key(parts[0]) == null) return null;
        try {
            Reminder item = new Reminder(parts[0], decode(parts[1]), decode(parts[2]), (Long) value);
            return item.thread.isEmpty() || item.message.isEmpty() || !key.equals(item.key()) ? null : item;
        } catch (IllegalArgumentException malformed) { return null; }
    }

    static long next(Map<String, ?> data) {
        long earliest = 0;
        for (Map.Entry<String, ?> entry : data.entrySet()) {
            Reminder item = read(entry.getKey(), entry.getValue());
            if (item != null && (earliest == 0 || item.at < earliest)) earliest = item.at;
        }
        return earliest;
    }

    /** A local time in a daylight-saving gap is not a valid choice. For an overlap use
     * the first occurrence still ahead. */
    static long at(LocalDate date, int hour, int minute, ZoneId zone, long now) {
        LocalDateTime local = date.atTime(hour, minute);
        for (ZoneOffset offset : zone.getRules().getValidOffsets(local)) {
            long value = local.toInstant(offset).toEpochMilli();
            if (value > now) return value;
        }
        return 0;
    }

    /** The next local morning or evening, including later today. */
    static long nextHour(int hour, ZoneId zone, long now) {
        LocalDate today = Instant.ofEpochMilli(now).atZone(zone).toLocalDate();
        long value = at(today, hour, 0, zone, now);
        return value == 0 ? at(today.plusDays(1), hour, 0, zone, now) : value;
    }

    boolean matches(NativeInbox.Message row) {
        return row != null && !row.event() && !row.unsent && row.kind != NativeInbox.KIND_VIEW_ONCE
                && !row.unsaved && thread.equals(row.threadId) && message.equals(row.id);
    }
}
