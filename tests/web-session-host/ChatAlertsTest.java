package org.messengpui.nativeapp;

/** Test the same local message-mute policy the service and inbox read. */
public final class ChatAlertsTest {
    private static int checks;
    private static void check(boolean ok) { if (!ok) throw new AssertionError("alert preference " + checks); ++checks; }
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
        for (String invalid : new String[]{"", "bad", "../7", " 8 ", null}) {
            try { ChatAlerts.file(invalid); throw new AssertionError("invalid owner"); }
            catch (IllegalArgumentException expected) { checks++; }
        }
        System.out.println("ChatAlertsTest passed " + checks + " checks");
    }
}
