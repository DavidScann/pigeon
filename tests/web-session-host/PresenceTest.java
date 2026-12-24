package org.messengpui.nativeapp;

public final class PresenceTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        checks++;
        if (!condition) throw new AssertionError(label);
    }

    private static final long NOW = 1_000_000_000L, MINUTE = 60_000, HOUR = 60 * MINUTE;

    public static void main(String[] args) {
        Presence presence = Presence.of(new String[] {
                "1", Long.toString(NOW + 10), Long.toString(NOW - HOUR),
                "2", "0", Long.toString(NOW - 5 * MINUTE),
                "3", "0", "0",
                "4", "soon", "0",
                "5", Long.toString(NOW), "0",
        });
        check(presence.active("1", NOW) && "Active now".equals(presence.line("1", NOW)), "active until its expiry");
        check(!presence.active("1", NOW + 10) && !presence.active("5", NOW), "nobody is active past it");
        check("Active 1 hour ago".equals(presence.line("1", NOW + 10)), "then when they were last");
        check(!presence.active("2", NOW) && "Active 5 minutes ago".equals(presence.line("2", NOW)), "last active");
        check(presence.line("3", NOW).isEmpty() && !presence.active("3", NOW), "nothing is known");
        check(presence.line("4", NOW).isEmpty() && presence.line("9", NOW).isEmpty(), "unreadable or unknown");
        check(Presence.NONE.line("1", NOW).isEmpty() && Presence.of(null) == Presence.NONE
                && Presence.of(new String[] {"1", "2"}) == Presence.NONE, "nothing read");

        check(presence.minutes("1", NOW) == 0 && presence.minutes("2", NOW) == 5 && presence.minutes("1", NOW + 10) == -1
                && presence.minutes("3", NOW) == -1 && presence.minutes("9", NOW) == -1, "only within the hour");
        check(Presence.spoken(0).equals(Presence.SPOKEN) && Presence.spoken(-1).isEmpty()
                && Presence.spoken(1).equals(", active 1 minute ago"), "and in words");

        Presence group = Presence.of(new String[] {"6", Long.toString(NOW + 5), "-1"});
        check(group.active("6", NOW) && group.group("6") && !presence.group("1") && group.line("6", NOW).equals("Active now")
                && group.line("6", NOW + 9).isEmpty() && group.minutes("6", NOW + 9) == -1, "a group is active or says nothing");

        String[][] ages = {
                {"-5000", "Active 1 minute ago"}, {"0", "Active 1 minute ago"}, {"119999", "Active 1 minute ago"},
                {"120000", "Active 2 minutes ago"}, {Long.toString(59 * MINUTE), "Active 59 minutes ago"},
                {Long.toString(HOUR), "Active 1 hour ago"}, {Long.toString(2 * HOUR), "Active 2 hours ago"},
                {Long.toString(24 * HOUR - 1), "Active 23 hours ago"}, {Long.toString(24 * HOUR), ""},
        };
        for (String[] age : ages)
            check(Presence.ago(Long.parseLong(age[0])).equals(age[1]), age[0] + ": " + Presence.ago(Long.parseLong(age[0])));

        for (int bits = 0; bits < 16; bits++) {
            boolean front = (bits & 1) != 0, connected = (bits & 2) != 0, data = (bits & 4) != 0,
                    battery = (bits & 8) != 0;
            check(Presence.mayAsk(front, connected, data, battery) == (bits == 3), "asking " + bits);
        }
        System.out.println("PresenceTest: " + checks + " checks passed");
    }
}
