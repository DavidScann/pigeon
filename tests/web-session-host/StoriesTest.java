package org.messengpui.nativeapp;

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

    /** The row of the last start. */
    private static void kept() {
        List<Stories.Person> all = Stories.people(new String[] {"8\tMe\t0\t1", "1\tAn\t1\t0", "3\tCy\t1\t0"});
        all.get(0).own = true;
        all.get(1).thread = "e2ee";
        Stories.fill(all.subList(0, 2), new String[] {"8\tn\t90000\t1\t0\tnote\tSong\tBand\t1500\tone\ttab\nand line",
                "1\told\t10\t0\t1\tphoto\t\t\t\t", "1\tnew\t90000\t0\t1\tphoto\t\t\t\t"}, Collections.emptySet());
        String text = Stories.keep(all);
        List<Stories.Person> back = Stories.kept(text, 90_001);
        check(back.size() == 3 && back.get(0).own && Stories.look(back.get(0)).equals(Stories.look(all.get(0))), "a note comes back as it was");
        check(back.get(0).noteCard().from == 1_500 && back.get(1).thread.equals("e2ee") && back.get(1).readBy == 0, "with its song, unread by this session");
        check(back.get(1).cards.size() == 1 && back.get(1).cards.get(0).id.equals("new") && back.get(1).unseenStory(), "without what has ended");
        check(back.get(2).cards == null && back.get(2).ring(), "one whose cards never came is as the tray says");
        check(Stories.kept(text, 900_000).get(0).cards.isEmpty() && Stories.kept("P\tx\u0001C\ty\u0001", 0).isEmpty(), "nothing old, nothing broken");
        all.get(0).cards = Collections.singletonList(new Stories.Card("", 5, true, false, "note", "", "", -1, "hi"));
        check(Stories.kept(Stories.keep(all), 6).get(0).cards.isEmpty(), "one still on its way is not kept");
    }

    private static boolean both(String title, String text) {
        return new Stories.Card("a", 0, true, false, "note", title, "", -1, text).both();
    }

    public static void main(String[] args) throws Exception {
        check(both("Song", "hi") && !both("", "hi") && !both("Song", ""), "only a note with a song and words needs two papers");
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
        check(cy.note().equals("hello\tthere, ♪ Song") && cy.cards.get(0).seen && !cy.ring() && cy.start() == 0, "a note has no ring");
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
        kept();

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

        Stories.Card sentNote = new Stories.Card("", 5, true, false, "note", "Song", "", 1_500, "hi");
        check(!sentNote.arrived(sentNote) && new Stories.Card("note-6", 5, true, false, "note", "Song", "", 1_500, "hi").arrived(sentNote),
                "what was sent is waited for");
        check(!new Stories.Card("note-6", 5, true, false, "note", "Song", "", -1, "hi").arrived(sentNote)
                && !new Stories.Card("note-5", 5, true, false, "note", "Song", "", 0, "old").arrived(sentNote), "with its song, and not the one before");

        List<SongPicker.Song> songs = SongPicker.read(new String[] {"9\t194107\tFor you\tOverdose\tnatori", "8\t20000\t\tShort\t", "7\tx\t\tBad\t", "6"});
        check(songs.size() == 2 && songs.get(0).title.equals("Overdose") && songs.get(0).latest() == 164_107, "songs, and how late a part may start");
        check(songs.get(1).artist.isEmpty() && songs.get(1).latest() == 0 && SongPicker.read(null).isEmpty(), "a short one starts at its beginning");
        check(SongPicker.clock(194_107).equals("3:14") && SongPicker.clock(5_000).equals("0:05"), "times");

        java.util.Map<String, int[]> points = SongPicker.points(new String[] {"9\t48000,32000,16000", "8\tx", "7"});
        check(points.size() == 1 && points.get("9")[0] == 48_000 && SongPicker.points(null).isEmpty(), "the best parts of songs");
        int[] fitting = SongTimeline.fitting(new int[] {48_000, 170_000, 164_107, 1_500}, 164_107);
        check(java.util.Arrays.equals(fitting, new int[] {48_000, 164_107, 1_500}), "a part that would run out starts earlier, and once");
        check(SongTimeline.nearest(47_000, fitting, 2_000) == 48_000 && SongTimeline.nearest(44_000, fitting, 2_000) == -1, "a frame catches only near a point");
        check(SongTimeline.nearest(20_000, new int[] {10_000, 26_000}, 20_000) == 26_000, "the nearer one");
        pieces();
        boolean[] read = new boolean[10];
        StringBuilder order = new StringBuilder();
        for (int slice; (slice = SongShape.next(read, 22_000, 10_000, true)) >= 0; read[slice] = true) order.append(slice);
        check(order.toString().startsWith("456") && order.length() == 10, "the part first, then all around it");
        check(SongShape.next(new boolean[] {false, true, true}, 5_000, 10_000, false) == -1, "only the part where data is paid for");
        check(SongShape.against(0.2f, 0.2f, 0.4f) == 0 && SongShape.against(0.5f, 0.2f, 0.4f) == 1 && SongShape.against(0.1f, 0.1f, 0.1f) == 0.5f, "loud against the rest");
        float[] steps = new float[40];
        java.util.Arrays.fill(steps, 0.5f);
        java.util.Arrays.fill(steps, 10, 20, -1);
        java.util.Arrays.fill(steps, 30, 40, 0.1f);
        check(SongShape.known(steps).length == 3 && Math.abs(SongShape.known(steps)[0] - 0.1f) < 0.001f, "what is not known does not count");
        int[] grey = new int[4], red = {0xff808080, 0xffc01010, 0xff000000, 0xffffffff};
        java.util.Arrays.fill(grey, 0xff777777);
        check(NoteStage.color(grey, 7) == 7, "a grey cover gives no color");
        check((NoteStage.color(red, 7) >> 16 & 255) >= 189 && (NoteStage.color(red, 7) & 255) < 40, "the vivid color of a cover");
        double[] sum = new double[2];
        int[] count = new int[2];
        SongShape.add(java.nio.ShortBuffer.wrap(new short[] {0, 0, 0, 0, 0, 0, 0, 0, 100, 0, 0, 0, 0, 0, 0, 0, 7, 0}), 2, 80, 0, sum, count);
        check(count[0] == 1 && count[1] == 1 && sum[1] == 10_000, "one channel, at its time");
        for (int band = 0; band < SongBands.COUNT; band++) {
            // Half a second of one tone at 44,100 a second, both channels.
            int hertz = new int[] {60, 350, 1_500, 8_000}[band];
            short[] tone = new short[44_100];
            for (int i = 0; i < tone.length; i++) tone[i] = (short) (10_000 * Math.sin(2 * Math.PI * hertz * (i / 2) / 44_100));
            SongBands bands = new SongBands(4);
            bands.add(java.nio.ShortBuffer.wrap(tone), 2, 44_100, -100_000);
            float[][] heard = new float[SongBands.COUNT][6];
            for (float[] line : heard) java.util.Arrays.fill(line, -1);
            bands.into(heard, 1);
            int strongest = 0;
            for (int i = 1; i < SongBands.COUNT; i++) if (heard[i][2] > heard[strongest][2]) strongest = i;
            check(strongest == band, "a tone of " + hertz + " shows in its own bar");
            check(heard[band][0] == -1 && heard[band][5] == -1 && heard[band][4] > 0, "only the steps that were heard");
        }
        float[] range = SongBands.range(new float[] {-1, 0.1f, 0.2f, 0.3f, -1});
        check(range[0] == 0.1f && range[1] == 0.3f && SongBands.range(new float[] {-1})[1] == 1, "a band against its own usual");
        check(Spring.LIVELY.getInterpolation(0) == 0 && Spring.LIVELY.getInterpolation(1) == 1 && Spring.CALM.lasts < 600, "a spring comes to rest");
        float most = 0;
        for (float at = 0; at < 1; at += 0.01f) most = Math.max(most, Spring.LIVELY.getInterpolation(at));
        check(most > 1.02f && most < 1.1f, "and goes a little past it before");

        System.out.println("PASS " + checks + " stories assertions.");
    }

    private static byte[] piece(int index, int length) {
        int from = index * MediaPieces.PIECE, size = Math.min(MediaPieces.PIECE, length - from);
        byte[] out = new byte[size + 4];
        java.nio.ByteBuffer.wrap(out).putInt(length);
        for (int i = 0; i < size; i++) out[i + 4] = (byte) ((from + i) * 31 >> 3);
        return out;
    }

    private static void pieces() throws Exception {
        int length = MediaPieces.PIECE * 20 + 100;
        List<Integer> asked = Collections.synchronizedList(new java.util.ArrayList<>());
        java.util.concurrent.atomic.AtomicInteger refusals = new java.util.concurrent.atomic.AtomicInteger(1);
        MediaPieces song = new MediaPieces(index -> {
            asked.add(index);
            if (index == 19 && refusals.getAndDecrement() > 0) return null;
            return index == 9 ? null : piece(index, length);
        });
        java.util.concurrent.LinkedBlockingQueue<Boolean> opened = new java.util.concurrent.LinkedBlockingQueue<>();
        song.open(opened::add);
        check(Boolean.TRUE.equals(opened.poll(5, java.util.concurrent.TimeUnit.SECONDS)) && song.length() == length, "the first piece tells the length");
        check(asked.equals(Collections.singletonList(0)), "and nothing else is asked for");
        byte[] into = new byte[50];
        int at = MediaPieces.PIECE * 13 - 20;
        check(song.readAt(at, into, 0, 50) == 50, "a read across two pieces is whole");
        boolean same = true;
        for (int i = 0; i < 50; i++) same &= into[i] == (byte) ((at + i) * 31 >> 3);
        check(same && !asked.contains(5) && !asked.contains(11), "it is the right place, and what was jumped over is not asked for");
        check(song.readAt(length - 10, into, 0, 50) == 10 && song.readAt(length, into, 0, 50) == -1, "it ends where it ends");
        check(song.readAt(MediaPieces.PIECE * 19, into, 0, 1) == 1 && !song.broken(), "a refusal is tried again");
        check(Collections.frequency(asked, 12) == 1 && Collections.frequency(asked, 13) == 1, "no piece twice");
        check(song.readAt(MediaPieces.PIECE * 9, into, 0, 1) == -1 && song.broken(), "one that cannot be had is said");
        song.close();
        check(song.readAt(0, into, 0, 1) == -1, "nothing after it was closed");

        java.util.concurrent.CountDownLatch never = new java.util.concurrent.CountDownLatch(1);
        MediaPieces stuck = new MediaPieces(index -> {
            try { never.await(); } catch (InterruptedException stopped) { /* Closed. */ }
            return null;
        });
        Thread reader = new Thread(() -> stuck.readAt(0, new byte[1], 0, 1));
        reader.start();
        Thread.sleep(50);
        stuck.close();
        reader.join(2_000);
        check(!reader.isAlive(), "closing lets go of who waits");
    }
}
