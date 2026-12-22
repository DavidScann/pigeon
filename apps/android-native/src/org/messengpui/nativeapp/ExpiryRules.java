package org.messengpui.nativeapp;

/** The plain half of disappearing messages: when to look again and what the chat header says. */
final class ExpiryRules {
    /** A deadline that is already here is looked at this soon, never in a tight loop. */
    static final long SOONEST_MS = 1_000;
    /** A sweep that failed is tried again after this long. */
    static final long RETRY_MS = 30_000;
    /** A posted notification outlives its deadline by this much, so a running app can first
     * repost the chat's other lines. Without one the system takes the whole notification down. */
    static final long NOTIFICATION_GRACE_MS = 10_000;

    private ExpiryRules() {}

    /** A sweep answers {@code next_deadline_ms << 1 | removed}, or -1 when it failed. */
    static boolean removed(long swept) { return swept >= 0 && (swept & 1) != 0; }

    /** The earliest deadline after a sweep, 0 for none. A failed sweep keeps what was known. */
    static long next(long swept, long known) { return swept >= 0 ? swept >> 1 : known; }

    /** How long the one timer waits, or -1 for no timer. */
    static long delayMs(long next, long now, boolean failed) {
        if (next <= 0) return -1;
        if (failed) return RETRY_MS;
        return Math.max(SOONEST_MS, next - now);
    }

    /** The timeout of a posted notification whose earliest line goes at {@code deadline}. */
    static long notificationMs(long deadline, long now) {
        return Math.max(0, deadline - now) + NOTIFICATION_GRACE_MS;
    }

    /** The header line for a setting of {@code lifetime_secs << 1 | after_read}, or null for none.
     * The timer is not attached to what this app sends, so the line says those stay. */
    static String line(long setting) {
        long seconds = setting >> 1;
        if (setting < 0 || seconds <= 0) return null;
        String when = (setting & 1) != 0 ? "after being seen" : "after " + length(seconds);
        return "Messages disappear " + when + " · Ones you send from this app stay";
    }

    private static String length(long seconds) {
        // A day is offered as "24 hours".
        if (seconds % 86_400 == 0 && seconds > 86_400) return count(seconds / 86_400, "day");
        if (seconds % 3_600 == 0) return count(seconds / 3_600, "hour");
        if (seconds % 60 == 0) return count(seconds / 60, "minute");
        return count(seconds, "second");
    }

    private static String count(long n, String unit) { return n + " " + unit + (n == 1 ? "" : "s"); }
}
