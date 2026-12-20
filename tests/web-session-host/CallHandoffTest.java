package org.messengpui.nativeapp;

import java.util.Arrays;

/** The deep links offered to Meta's Messenger. Only the pure link builder runs here. */
public final class CallHandoffTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    public static void main(String[] args) {
        check(CallHandoff.links("100000000000002").equals(Arrays.asList(
                "fb-messenger://user/100000000000002", "https://m.me/100000000000002")), "digits give both links, scheme first");
        check(CallHandoff.links(null).isEmpty() && CallHandoff.links("").isEmpty(), "no peer, no link");
        for (String bad : new String[]{"12a", "12/../x", "12?x=1", "1 2", "-1", "1\n2", "123456789012345678901234567890"})
            check(CallHandoff.links(bad).isEmpty(), "refused: " + bad.replace('\n', ' '));
        System.out.println("CallHandoffTest: " + checks + " checks");
    }
}
