package org.messengpui.nativeapp;

import java.util.Arrays;
import java.util.Collections;
import java.util.HashMap;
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

    private static String order(List<Stories.Person> all, Map<String, Integer> minutes, long now) {
        StringBuilder names = new StringBuilder();
        for (Stories.Person person : Stories.row(all, new HashMap<>(), minutes, now)) names.append(person.name);
        return names.toString();
    }

    /** What moves someone in the row. */
    private static void order() {
        List<Stories.Person> all = Stories.people(new String[] {"1\tA\t1\t1", "2\tB\t1\t1", "3\tC\t1\t1", "4\tD\t0\t1"});
        Stories.fill(all.subList(0, 3), new String[] {"1\ta\t0\t1\t0\tphoto\t\t\t\t", "2\tb\t0\t1\t0\tphoto\t\t\t\t",
                "3\tc\t0\t0\t1\tnote\t\t\t\thi"}, Collections.emptySet());
        Map<String, Integer> minutes = new HashMap<>();
        long day = 86_400;
        check(order(all, minutes, 0).equals("CAB"), "a new note goes first");
        check(order(all, minutes, day).equals("ABC"), "one about to end adds nothing");
        minutes.put("2", 0);
        check(order(all, minutes, day).equals("BAC"), "who is active goes first");
        minutes.put("2", 59);
        check(order(all, minutes, day).equals("ABC"), "and less so the longer ago it was");
        minutes.clear();
        all.get(1).cards.get(0).seen = false;
        check(order(all, minutes, day).equals("BAC"), "a story not seen yet lifts");
        all.get(1).cards.get(0).seen = true;
        check(order(all, minutes, day).equals("ABC"), "and no longer once it is");
        all.get(2).cards.get(0).answered = true;
        check(order(all, minutes, 0).equals("ABC"), "a note answered goes last");
        minutes.put("4", 0);
        check(order(all, minutes, 0).equals("DABC"), "someone with nothing up is there while active");
    }

    public static void main(String[] args) {
        check(Stories.people(null) == null, "no answer is not an empty one");
        List<Stories.Person> all = Stories.people(new String[] {"1\tAn\t1\t0", "bad", "2\tBo\t0\t0", "3\tCy\t1\t1", "4\tDi\t1\t0"});
        check(all.size() == 4 && all.get(0).ring() && !all.get(1).ring() && !all.get(2).unseenStory(), "as the tray says, before the cards");

        List<List<Stories.Person>> groups = Stories.groups(all);
        check(groups.size() == 1 && groups.get(0).size() == 3, "only those with something up are asked about");
        Stories.fill(groups.get(0), new String[] {
                "1\ta\t10\t1\t0\tnote\tSong\tBand\t40000\t", "1\tb\t11\t0\t1\tphoto\t\t\t\t", "1\tc\tnever\t0\t0\tphoto\t\t\t\t",
                "3\td\t12\t0\t0\tnote\tSong\t\t\thello\tthere", "9\te\t13\t0\t0\tnote\t\t\t\tnobody"}, new HashSet<>(Collections.singleton("d")));
        Stories.Person an = all.get(0), cy = all.get(2), di = all.get(3);
        check(an.cards.size() == 2 && an.note().equals("♪ Song · Band") && an.hasStory() && an.ring() && an.unseenStory(), "a song and a photo");
        check(an.cards.get(0).from == 40_000 && an.cards.get(1).from == -1, "where the song starts");
        check(!an.cards.get(0).answer && an.cards.get(1).answer, "what takes an answer");
        check(an.start() == 0 && an.stories().equals(an.cards.subList(1, 2)), "the viewer has no notes");
        check(cy.note().equals("hello\tthere") && cy.cards.get(0).seen && !cy.ring() && cy.start() == 0, "a note has no ring");
        check(di.cards.isEmpty(), "asked about, with nothing left");
        Stories.fill(Collections.singletonList(an), null, Collections.emptySet());
        check(an.cards.size() == 2, "a failure keeps what was there");

        Map<String, String> active = new LinkedHashMap<>();
        active.put("7", "Ed");
        active.put("2", "Nickname");
        Map<String, Integer> minutes = new HashMap<>();
        minutes.put("7", 0);
        minutes.put("2", 0);
        List<Stories.Person> row = Stories.row(all, active, minutes, 100);
        StringBuilder names = new StringBuilder();
        for (Stories.Person person : row) names.append(person.name).append(' ');
        check(names.toString().equals("An Bo Cy Ed "), "close and active, or close with a new note and story: " + names);
        check(Stories.viewable(row).equals(Collections.singletonList(an)), "the viewer goes through those with a story");

        order();

        String[] many = new String[100];
        for (int i = 0; i < many.length; i++) many[i] = i + "\tP\t1\t0";
        groups = Stories.groups(Stories.people(many));
        check(groups.size() == 8 && groups.get(7).size() == 5, "no more than fit in the row");
        check(Stories.row(Stories.people(many), active, minutes, 100).size() == Stories.MOST, "nor in the row itself");

        check(Stories.ago(100, 130).equals("Just now") && Stories.ago(0, 300).equals("5m") && Stories.ago(0, 7_300).equals("2h")
                && Stories.ago(500, 100).equals("Just now"), "how long ago");
        // An encrypted chat has an ID of its own: its person is in the row once.
        an.thread = "e2ee";
        active.clear();
        active.put("e2ee", "An's nickname");
        minutes.clear();
        minutes.put("e2ee", 5);
        row = Stories.row(all, active, minutes, 100);
        check(row.size() == 2 && row.get(0) == an && an.minutes == 5 && cy.minutes == -1 && an.face().equals("e2ee"), "the same person");
        // The account itself is first, with nothing up too, and the viewer never comes to it from another.
        Stories.Person me = Stories.people(new String[] {"8\tMe\t0\t1"}).get(0);
        me.own = true;
        all.add(2, me);
        row = Stories.row(all, active, minutes, 100);
        check(row.size() == 3 && row.get(0) == me && row.get(1) == an, "the own one first");
        me.cards = an.cards;
        check(Stories.viewable(row).equals(Collections.singletonList(an)), "and by itself");
        check(Stories.audience("CONTACTS").equals("Friends and connections") && Stories.audience("CUSTOM").equals("Custom"), "audiences");

        check(place(1_080, 1_920).equals("0 0 1080 1920"), "a page as it is");
        check(place(200, 100).equals("0 690 1080 1230"), "a wide one in the middle");
        check(place(100, 400).equals("300 0 780 1920"), "a tall one in the middle");
        // One on its way and the one it became say the same, but only the second can be deleted.
        me.cards = Collections.singletonList(new Stories.Card("", 5, true, false, "note", "", "", -1, "hi"));
        List<Object> sent = Stories.look(me);
        me.cards = Collections.singletonList(new Stories.Card("note-5", 5, true, false, "note", "", "", -1, "hi"));
        check(!Stories.look(me).equals(sent) && Stories.look(me).equals(Stories.look(me)), "the row takes the one that arrived");

        List<SongPicker.Song> songs = SongPicker.read(new String[] {"9\t194107\tFor you\tOverdose\tnatori", "8\t20000\t\tShort\t", "7\tx\t\tBad\t", "6"});
        check(songs.size() == 2 && songs.get(0).title.equals("Overdose") && songs.get(0).latest() == 164_107, "songs, and how late a part may start");
        check(songs.get(1).artist.isEmpty() && songs.get(1).latest() == 0 && SongPicker.read(null).isEmpty(), "a short one starts at its beginning");
        check(SongPicker.clock(194_107).equals("3:14") && SongPicker.clock(5_000).equals("0:05"), "times");

        System.out.println("PASS " + checks + " stories assertions.");
    }
}
