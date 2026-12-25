package org.messengpui.nativeapp;

import java.util.Arrays;
import java.util.Collections;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** The row of notes and stories, as plain data. */
public final class StoriesTest {
    private static int checks;

    private static void check(boolean condition, String message) {
        checks++;
        if (!condition) throw new AssertionError(message);
    }

    private static String place(int width, int height) {
        float[] at = StoryPhoto.place(width, height);
        return Math.round(at[0]) + " " + Math.round(at[1]) + " " + Math.round(at[2]) + " " + Math.round(at[3]);
    }

    public static void main(String[] args) {
        check(Stories.people(null) == null, "no answer is not an empty one");
        List<Stories.Person> all = Stories.people(new String[] {"1\tAn\t1\t0", "bad", "2\tBo\t0\t0", "3\tCy\t1\t1", "4\tDi\t1\t0"});
        check(all.size() == 4 && all.get(0).ring() && !all.get(1).ring() && all.get(2).seen(), "as the tray says, before the cards");

        List<List<Stories.Person>> groups = Stories.groups(all);
        check(groups.size() == 1 && groups.get(0).size() == 3, "only those with something up are asked about");
        Stories.fill(groups.get(0), new String[] {
                "1\ta\t10\t1\t0\tnote\tSong\tBand\t", "1\tb\t11\t0\t1\tphoto\t\t\t", "1\tc\tnever\t0\t0\tphoto\t\t\t",
                "3\td\t12\t0\t0\tnote\tSong\t\thello\tthere", "9\te\t13\t0\t0\tnote\t\t\tnobody"}, new HashSet<>(Collections.singleton("d")));
        Stories.Person an = all.get(0), cy = all.get(2), di = all.get(3);
        check(an.cards.size() == 2 && an.note().equals("♪ Song · Band") && an.hasStory() && an.ring() && !an.seen(), "a song and a photo");
        check(!an.cards.get(0).answer && an.cards.get(1).answer, "what takes an answer");
        check(an.start() == 1, "it starts at the first not seen");
        check(cy.note().equals("hello\tthere") && cy.seen() && !cy.ring() && cy.start() == 0, "a note opened here has no ring");
        check(di.cards.isEmpty(), "asked about, with nothing left");
        Stories.fill(Collections.singletonList(an), null, Collections.emptySet());
        check(an.cards.size() == 2, "a failure keeps what was there");

        Map<String, String> active = new LinkedHashMap<>();
        active.put("7", "Ed");
        active.put("2", "Nickname");
        List<Stories.Person> row = Stories.row(all, active);
        StringBuilder names = new StringBuilder();
        for (Stories.Person person : row) names.append(person.name).append(' ');
        check(names.toString().equals("Bo Ed An Cy "), "who is active first, in the server's order: " + names);
        check(Stories.viewable(row).equals(Arrays.asList(an, cy)), "the viewer goes through those with cards");

        String[] many = new String[100];
        for (int i = 0; i < many.length; i++) many[i] = i + "\tP\t1\t0";
        groups = Stories.groups(Stories.people(many));
        check(groups.size() == 8 && groups.get(7).size() == 5, "no more than fit in the row");
        check(Stories.row(Stories.people(many), active).size() == Stories.MOST, "nor in the row itself");

        check(Stories.ago(100, 130).equals("Just now") && Stories.ago(0, 300).equals("5m") && Stories.ago(0, 7_300).equals("2h")
                && Stories.ago(500, 100).equals("Just now"), "how long ago");
        // An encrypted chat has an ID of its own: its person is in the row once.
        an.thread = "e2ee";
        active.clear();
        active.put("e2ee", "An's nickname");
        row = Stories.row(all, active);
        check(row.size() == 2 && row.get(0) == an && an.in(active.keySet()) && an.face().equals("e2ee"), "the same person");
        // The account itself is first, with nothing up too, and the viewer never comes to it from another.
        Stories.Person me = Stories.people(new String[] {"8\tMe\t0\t1"}).get(0);
        me.own = true;
        all.add(2, me);
        row = Stories.row(all, active);
        check(row.size() == 3 && row.get(0) == me && row.get(1) == an, "the own one first");
        me.cards = an.cards;
        check(Stories.viewable(row).equals(Arrays.asList(an, cy)), "and by itself");
        check(Stories.audience("CONTACTS").equals("Friends and connections") && Stories.audience("CUSTOM").equals("Custom"), "audiences");

        check(place(1_080, 1_920).equals("0 0 1080 1920"), "a page as it is");
        check(place(200, 100).equals("0 690 1080 1230"), "a wide one in the middle");
        check(place(100, 400).equals("300 0 780 1920"), "a tall one in the middle");
        System.out.println("PASS " + checks + " stories assertions.");
    }
}
