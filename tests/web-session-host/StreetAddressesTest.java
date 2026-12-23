package org.messengpui.nativeapp;

import java.util.ArrayDeque;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.RejectedExecutionException;

/** Which stretches of a message are marked as addresses, and that asking never happens in line. All made up. */
public final class StreetAddressesTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static StreetAddresses.Found found(int start, int end, float score) {
        return new StreetAddresses.Found(start, end, score);
    }

    private static String ranges(List<int[]> ranges) {
        StringBuilder all = new StringBuilder();
        for (int[] range : ranges) all.append(range[0]).append('-').append(range[1]).append(' ');
        return all.toString().trim();
    }

    public static void main(String[] args) {
        String text = "Meet at 1 Sample Road, Sampleton tomorrow";
        check(StreetAddresses.possible(text), "worth asking");
        for (String other : new String[] {null, "", "1 Road", "no number in these words", "1234 5678 90",
                new String(new char[2001]).replace('\0', 'a') + "1"}) {
            check(!StreetAddresses.possible(other), "not asked");
        }
        check("8-32".equals(ranges(StreetAddresses.sure(text, Arrays.asList(found(8, 32, .9f))))), "sure");
        check(StreetAddresses.sure(text, Arrays.asList(found(8, 32, .5f), found(8, 32, Float.NaN))).isEmpty(),
                "not sure");
        check(StreetAddresses.sure(text, Arrays.asList(found(-1, 5, 1), found(5, 5, 1), found(30, 400, 1))).isEmpty(),
                "outside the text");
        check("0-10 10-12".equals(ranges(StreetAddresses.sure(text,
                Arrays.asList(found(10, 12, 1), found(0, 10, 1), found(5, 15, 1))))), "no overlap, in order");
        String longText = new String(new char[600]).replace('\0', 'a');
        check(StreetAddresses.sure(longText, Arrays.asList(found(0, 301, 1))).isEmpty(), "too long for an address");
        check("geo:0,0?q=1%20Sample%20Road%2C%20Town%26z%3D1".equals(StreetAddresses.geo(" 1 Sample\nRoad, Town&z=1 ")),
                StreetAddresses.geo(" 1 Sample\nRoad, Town&z=1 "));

        ArrayDeque<Runnable> work = new ArrayDeque<>(), main = new ArrayDeque<>();
        int[] asked = {0};
        boolean[] full = {false};
        StreetAddresses streets = new StreetAddresses(value -> {
            asked[0]++;
            return value.startsWith("Meet") ? Arrays.asList(found(8, 32, 1)) : Collections.emptyList();
        }, task -> {
            if (full[0]) throw new RejectedExecutionException();
            work.add(task);
        }, main::add);
        int[] told = {0};
        streets.find(text, r -> told[0]++);
        streets.find(text, r -> told[0]++);
        check(asked[0] == 0 && told[0] == 0 && work.size() == 1, "asked once, and not in line");
        work.remove().run();
        check(told[0] == 0, "told only on the main thread");
        main.remove().run();
        check(told[0] == 2, "both rows are told");
        streets.find(text, r -> told[0]++);
        check(told[0] == 3 && work.isEmpty(), "known at once the next time");
        String none = "Room 12 is free today";
        streets.find(none, r -> told[0]++);
        work.remove().run();
        main.remove().run();
        streets.find(none, r -> told[0]++);
        check(told[0] == 3 && work.isEmpty() && asked[0] == 2, "no address is remembered too");
        full[0] = true;
        streets.find("Meet at 2 Sample Road, Sampleton", r -> told[0]++);
        full[0] = false;
        streets.find("Meet at 2 Sample Road, Sampleton", r -> told[0]++);
        check(work.size() == 1, "a busy worker is asked again later");
        System.out.println("StreetAddressesTest: " + checks + " checks passed");
    }
}
