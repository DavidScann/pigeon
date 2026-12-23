package org.messengpui.nativeapp;

import java.util.Arrays;
import java.util.Collections;

/** The recent searches as they are stored: chat IDs only, newest first, at most ten. */
public final class RecentSearchesTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    public static void main(String[] args) {
        check(RecentSearches.parse(null).isEmpty() && RecentSearches.parse("").isEmpty(), "nothing saved");
        String saved = RecentSearches.added(RecentSearches.added("", "1"), "2");
        check(RecentSearches.parse(saved).equals(Arrays.asList("2", "1")), "newest first");
        check(RecentSearches.parse(RecentSearches.added(saved, "1")).equals(Arrays.asList("1", "2")),
                "opened again, listed once");
        for (int i = 3; i <= 12; i++) saved = RecentSearches.added(saved, "" + i);
        check(RecentSearches.parse(saved).size() == RecentSearches.MAX
                && RecentSearches.parse(saved).get(0).equals("12") && !RecentSearches.parse(saved).contains("2"),
                "the last ten");
        check(saved.split("\n").length == RecentSearches.MAX, "and no more are stored");
        check(RecentSearches.removed("a\nb", "a").equals("b"), "one removed");
        check(RecentSearches.added("a", null).equals("a") && RecentSearches.added("a", "").equals("a")
                && RecentSearches.added("a", "two\nlines").equals("a"), "only an ID is kept");
        check(RecentSearches.parse("a\n\na").equals(Collections.singletonList("a")), "a damaged file");
        check(!RecentSearches.preferencesName("1").equals(RecentSearches.preferencesName("2")), "per account");
        System.out.println("PASS " + checks + " recent search checks.");
    }
}
