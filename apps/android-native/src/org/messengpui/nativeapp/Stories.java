package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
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
        /** Whether its owner takes an answer. */
        final boolean answer;

        Card(String id, long at, boolean seen, boolean answer, String kind, String title, String artist, String text) {
            this.id = id;
            this.at = at;
            this.seen = seen;
            this.answer = answer;
            this.kind = kind;
            this.title = title;
            this.artist = artist;
            this.text = text;
        }

        boolean note() { return kind.equals("note"); }
        boolean video() { return kind.equals("video"); }

        /** What a note says: its words, else its song. */
        String words() { return !text.isEmpty() ? text : title.isEmpty() ? "" : "♪ " + song(); }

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
        /** The account itself, which is always in the row and first. */
        boolean own;

        Person(String id, String name, boolean up, boolean seen) {
            this.id = id;
            this.name = name;
            this.up = up;
            seenFirst = seen;
        }

        /** Whether they are among these chats. */
        boolean in(Set<String> chats) { return chats.contains(id) || thread != null && chats.contains(thread); }

        /** What their picture goes by. */
        String face() { return thread == null ? id : thread; }

        /** The words over the picture, empty without a note. */
        String note() {
            if (cards != null) for (Card card : cards) if (card.note()) return card.words();
            return "";
        }

        boolean hasStory() {
            if (cards != null) for (Card card : cards) if (!card.note()) return true;
            return false;
        }

        boolean seen() {
            if (cards == null) return seenFirst;
            for (Card card : cards) if (!card.seen) return false;
            return true;
        }

        /** Where the viewer starts: the first one not seen, else the first. */
        int start() {
            if (cards != null) for (int i = 0; i < cards.size(); i++) if (!cards.get(i).seen) return i;
            return 0;
        }

        /** A ring says there is a story, or a note not opened yet. */
        boolean ring() { return up && (cards == null || hasStory() || !seen()); }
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
            String[] part = line.split("\t", 9);
            List<Card> own = part.length == 9 ? cards.get(part[0]) : null;
            if (own == null) continue;
            try { own.add(new Card(part[1], Long.parseLong(part[2]), part[3].equals("1") || opened.contains(part[1]), part[4].equals("1"),
                    part[5], part[6], part[7], part[8])); }
            catch (NumberFormatException unreadable) { /* Left out. */ }
        }
        for (Person person : asked) person.cards = cards.get(person.id);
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
     * The row: who is active, in the server's order and then the ones it did not name, before those who only have
     * something up, as Messenger has it.
     *
     * @param active ID and name of each chat whose other person is active
     */
    static List<Person> row(List<Person> people, Map<String, String> active) {
        List<Person> row = new ArrayList<>();
        Set<String> named = new HashSet<>();
        for (Person person : people) if (person.own && named.add(person.id)) row.add(person);
        for (Person person : people)
            if (person.in(active.keySet()) && named.add(person.id)) {
                row.add(person);
                if (person.thread != null) named.add(person.thread);
            }
        for (Map.Entry<String, String> one : active.entrySet()) {
            if (!named.add(one.getKey())) continue;
            Person chat = new Person(one.getKey(), one.getValue(), false, false);
            chat.thread = one.getKey();
            row.add(chat);
        }
        for (Person person : people) {
            boolean shown = person.up && (person.cards == null || !person.cards.isEmpty());
            if (shown && named.add(person.id)) row.add(person);
        }
        return row.size() > MOST ? new ArrayList<>(row.subList(0, MOST)) : row;
    }

    /** Those of the row the viewer goes through, which has the own ones by themselves. */
    static List<Person> viewable(List<Person> row) {
        List<Person> found = new ArrayList<>();
        for (Person person : row) if (!person.own && person.cards != null && !person.cards.isEmpty()) found.add(person);
        return found;
    }

    /** What makes a row look different, to draw it again only then. */
    static List<Object> look(Person person, boolean active) {
        return Arrays.asList(person.id, person.name, person.note(), person.ring(), person.seen(), active, person.own);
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
