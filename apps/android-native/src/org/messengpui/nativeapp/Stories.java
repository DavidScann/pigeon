package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashSet;
import java.util.IdentityHashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * Who has a note or a story up, as the lines of {@link NativeStories} say it. Plain data: main thread only once
 * it is shown, and no Android in it.
 */
final class Stories {
    /** People asked about in one request; the server refuses more. */
    static final int TOGETHER = 5;
    /** What a story can be reacted to with, in Facebook's order. */
    static final String[] REACTIONS = {"\uD83D\uDC4D", "\u2764\uFE0F", "\uD83D\uDE06", "\uD83D\uDE2E", "\uD83D\uDE22", "\uD83D\uDE21", "\uD83E\uDD17"};
    /** Longest note, in UTF-16 units. */
    static final int NOTE_LIMIT = 60;
    /** Most people in the row. */
    static final int MOST = 40;

    static final class Card {
        final String id, kind, title, artist, text;
        final long at;
        boolean seen;
        /** A note answered from here. */
        boolean answered;
        /** Whether its owner takes an answer. */
        final boolean answer;
        /** Where in its recording a note's song starts, in milliseconds, or -1 when it cannot be played. */
        final int from;
        /** The number of the listed song that was just picked for it, while the server's own note is on its way. */
        String tune;

        Card(String id, long at, boolean seen, boolean answer, String kind, String title, String artist, int from, String text) {
            this.id = id;
            this.at = at;
            this.seen = seen;
            this.answer = answer;
            this.kind = kind;
            this.title = title;
            this.artist = artist;
            this.from = from;
            this.text = text;
        }

        boolean note() { return kind.equals("note"); }
        boolean video() { return kind.equals("video"); }

        /** What a note says: its words, then its song. */
        String words() { return title.isEmpty() ? text : (text.isEmpty() ? "" : text + ", ") + "♪ " + song(); }

        /** Whether it has a song and words, which stand on two papers: the song over the picture, the words under it. */
        boolean both() { return !title.isEmpty() && !text.isEmpty(); }

        /** Whether this is what became of {@code sent}, which the server may take a while to tell of. */
        boolean arrived(Card sent) {
            return note() && !id.isEmpty() && text.equals(sent.text) && title.equals(sent.title) && (sent.from < 0 || from >= 0);
        }

        String song() { return artist.isEmpty() ? title : title + " · " + artist; }
    }

    static final class Person {
        final String id, name;
        final boolean up;
        /** What the row knew before the cards came. */
        private final boolean seenFirst;
        /** The one-to-one chat with them here, null without one. An encrypted one has an ID of its own. */
        String thread;
        /** Null until they have been read. */
        List<Card> cards;
        /** The session that read the cards, and that alone can open them; 0 for those kept from an earlier start. */
        long readBy;
        /** The account itself, which is always in the row and first. */
        boolean own;
        /** Since they were active, 0 for now, -1 for longer than an hour or not known. */
        int minutes = -1;

        Person(String id, String name, boolean up, boolean seen) {
            this.id = id;
            this.name = name;
            this.up = up;
            seenFirst = seen;
        }

        /** What their picture goes by. */
        String face() { return thread == null ? id : thread; }

        /** The words over the picture, empty without a note. */
        String note() {
            Card card = noteCard();
            return card == null ? "" : card.words();
        }

        Card noteCard() {
            if (cards != null) for (Card card : cards) if (card.note()) return card;
            return null;
        }

        boolean unseenStory() {
            if (cards == null) return up && !seenFirst;
            for (Card card : cards) if (!card.note() && !card.seen) return true;
            return false;
        }

        boolean hasStory() {
            if (cards != null) for (Card card : cards) if (!card.note()) return true;
            return false;
        }

        /** The cards without the note, which has a sheet of its own. */
        List<Card> stories() {
            List<Card> found = new ArrayList<>();
            if (cards != null) for (Card card : cards) if (!card.note()) found.add(card);
            return found;
        }

        /** Where the viewer starts in {@link #stories}: the first one not seen, else the first. */
        int start() {
            List<Card> stories = stories();
            for (int i = 0; i < stories.size(); i++) if (!stories.get(i).seen) return i;
            return 0;
        }

        /** A ring says there is a story. */
        boolean ring() { return cards == null ? up : hasStory(); }
    }

    private Stories() {}

    /** Null for no answer. A line that does not read is left out. */
    static List<Person> people(String[] lines) {
        if (lines == null) return null;
        List<Person> found = new ArrayList<>();
        for (String line : lines) {
            String[] part = line.split("\t", -1);
            if (part.length == 4) found.add(new Person(part[0], part[1], part[2].equals("1"), part[3].equals("1")));
        }
        return found;
    }

    /**
     * Puts the cards on their people. Those asked for who are not in the answer have none.
     *
     * @param opened the ones opened here: with read receipts off the server does not know
     */
    static void fill(List<Person> asked, String[] lines, Set<String> opened) {
        if (lines == null) return;
        Map<String, List<Card>> cards = new LinkedHashMap<>();
        for (Person person : asked) cards.put(person.id, new ArrayList<>());
        for (String line : lines) {
            String[] part = line.split("\t", 10);
            List<Card> own = cards.get(part[0]);
            Card card = own == null ? null : card(part, opened);
            if (card != null) own.add(card);
        }
        for (Person person : asked) person.cards = cards.get(person.id);
    }

    /** Between the lines of a kept row; a note may have line breaks. */
    private static final String END = "\u0001";
    /** How long a note or a story is up, in seconds. */
    private static final long UP = 86_400;

    /** The row as text, for {@link #kept} to read at the next start. Cards still on their way are left out. */
    static String keep(List<Person> people) {
        StringBuilder all = new StringBuilder();
        for (Person person : people) {
            all.append(String.join("\t", "P", person.id, person.name, flag(person.up), flag(!person.unseenStory()), flag(person.own),
                    flag(person.cards != null), person.thread == null ? "" : person.thread)).append(END);
            if (person.cards != null) for (Card card : person.cards) if (!card.id.isEmpty())
                all.append(String.join("\t", "C", card.id, Long.toString(card.at), flag(card.seen), flag(card.answer), card.kind,
                        card.title, card.artist, card.from < 0 ? "" : Integer.toString(card.from), card.text)).append(END);
        }
        return all.toString();
    }

    private static String flag(boolean on) { return on ? "1" : "0"; }

    /** What {@link #keep} wrote, without what has ended since. A line that does not read is left out. */
    static List<Person> kept(String all, long now) {
        List<Person> found = new ArrayList<>();
        Person person = null;
        for (String line : all.split(END)) {
            if (line.startsWith("P\t")) {
                String[] part = line.split("\t", -1);
                person = null;
                if (part.length != 8) continue;
                person = new Person(part[1], part[2], part[3].equals("1"), part[4].equals("1"));
                person.own = part[5].equals("1");
                if (part[6].equals("1")) person.cards = new ArrayList<>();
                if (!part[7].isEmpty()) person.thread = part[7];
                found.add(person);
            } else if (line.startsWith("C\t") && person != null && person.cards != null) {
                Card card = card(line.split("\t", 10), Collections.<String>emptySet());
                if (card != null && now - card.at < UP) person.cards.add(card);
            }
        }
        return found;
    }

    /** Null for one that does not read. */
    private static Card card(String[] part, Set<String> opened) {
        if (part.length != 10) return null;
        try {
            return new Card(part[1], Long.parseLong(part[2]), part[3].equals("1") || opened.contains(part[1]), part[4].equals("1"),
                    part[5], part[6], part[7], part[8].isEmpty() ? -1 : Integer.parseInt(part[8]), part[9]);
        } catch (NumberFormatException unreadable) { return null; }
    }

    /** Those with something up, in groups of as many as one request may name. */
    static List<List<Person>> groups(List<Person> people) {
        List<List<Person>> groups = new ArrayList<>();
        int count = 0;
        for (Person person : people) {
            if (!person.up || count == MOST) continue;
            if (count++ % TOGETHER == 0) groups.add(new ArrayList<>());
            groups.get(groups.size() - 1).add(person);
        }
        return groups;
    }

    /**
     * The row, in the order Messenger's own formula gives: closeness, being active, a fresh note and a story not seen
     * yet lift someone; a note answered already puts them last. The account itself is first.
     *
     * @param people as the server lists them, the closest first
     * @param names of each one-to-one chat whose person is active or was within the hour
     * @param minutes since when, by chat, 0 for active now
     * @param now Unix seconds
     */
    static List<Person> row(List<Person> people, Map<String, String> names, Map<String, Integer> minutes, long now) {
        List<Person> row = new ArrayList<>(), others = new ArrayList<>();
        Set<String> named = new HashSet<>();
        Map<Person, Double> scores = new IdentityHashMap<>();
        for (Person person : people) if (person.own && named.add(person.id)) row.add(person);
        int place = 0;
        for (Person person : people) {
            if (person.own) continue;
            int at = place++;
            Integer since = minutes.get(person.id);
            if (since == null && person.thread != null) since = minutes.get(person.thread);
            person.minutes = since == null ? -1 : since;
            boolean shown = person.up && (person.cards == null || !person.cards.isEmpty());
            if (!shown && since == null || !named.add(person.id)) continue;
            if (person.thread != null) named.add(person.thread);
            scores.put(person, score(person, at, now));
            others.add(person);
        }
        for (Map.Entry<String, String> one : names.entrySet()) {
            if (!named.add(one.getKey())) continue;
            Person chat = new Person(one.getKey(), one.getValue(), false, false);
            chat.thread = one.getKey();
            Integer since = minutes.get(one.getKey());
            chat.minutes = since == null ? -1 : since;
            scores.put(chat, score(chat, Integer.MAX_VALUE, now));
            others.add(chat);
        }
        Collections.sort(others, (a, b) -> Double.compare(scores.get(b), scores.get(a)));
        row.addAll(others);
        return row.size() > MOST ? new ArrayList<>(row.subList(0, MOST)) : row;
    }

    /**
     * The order of the row. The web
     * list gives the order of closeness but not its number, so that is a curve through the numbers the phone app had
     * for the same people (0.03 off on average). The number a story has there is not known here: a usual one.
     */
    static double score(Person person, int place, long now) {
        double score = .034 + .589 * Math.exp(-place / 22d);
        if (person.minutes >= 0) score += .416 * (1 - person.minutes / 60d);
        Card note = person.noteCard();
        if (note != null) score += note.answered ? -500 : .4 * Math.max(0, Math.min(1, 1 - (now - note.at) / 86_400d));
        if (person.unseenStory()) score += .2 * .7;
        return score;
    }

    /** Those of the row the viewer goes through, which has the own ones by themselves. */
    static List<Person> viewable(List<Person> row) {
        List<Person> found = new ArrayList<>();
        for (Person person : row) if (!person.own && person.hasStory()) found.add(person);
        return found;
    }

    /** What makes a row look or open differently, to draw it again only then. */
    static List<Object> look(Person person) {
        List<String> cards = new ArrayList<>();
        if (person.cards != null) for (Card card : person.cards) cards.add(card.id);
        return Arrays.asList(cards, person.id, person.name, person.note(), person.ring(), person.unseenStory(), person.minutes, person.own);
    }

    /** An audience of a note as Messenger names it. */
    static String audience(String code) {
        return code.equals("CONTACTS") ? "Friends and connections" : code.equals("FRIENDS") ? "Friends"
                : code.equals("PUBLIC") ? "Public" : "Custom";
    }

    /** "5m", "3h": how long ago, as the viewer says it. */
    static String ago(long at, long now) {
        long minutes = Math.max(0, (now - at) / 60);
        return minutes < 1 ? "Just now" : minutes < 60 ? minutes + "m" : minutes / 60 + "h";
    }
}
