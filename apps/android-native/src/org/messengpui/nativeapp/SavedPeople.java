package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/** People saved on this phone as ID and name pairs, and which of them a typed text finds. No Android types. */
final class SavedPeople {
    private SavedPeople() {}

    static final class Person {
        /** The name is empty when none is saved. */
        final String id, name;
        /** Their one-to-one chat, where the list opens it; else empty. */
        final String thread;
        /** On the list of blocked people: Messenger itself named this person, whether or not this app has seen them. */
        final boolean fromMessenger;

        Person(String id, String name) {
            this(id, name, "");
        }

        Person(String id, String name, String thread) {
            this(id, name, thread, false);
        }

        Person(String id, String name, String thread, boolean fromMessenger) {
            this.id = id;
            this.name = name;
            this.thread = thread;
            this.fromMessenger = fromMessenger;
        }

        String shown() { return name.isEmpty() ? "Name not saved yet" : name; }
    }

    /** Pairs of ID and name, in their order; anything else is nobody. */
    static List<Person> parse(String[] read) {
        List<Person> people = new ArrayList<>();
        if (read == null || read.length % 2 != 0) return people;
        for (int i = 0; i < read.length; i += 2) people.add(new Person(read[i], read[i + 1]));
        return people;
    }

    /** ID, name and chat (or empty) for each; anything else is nobody. */
    static List<Person> withChats(String[] read) {
        List<Person> people = new ArrayList<>();
        if (read == null || read.length % 3 != 0) return people;
        for (int i = 0; i < read.length; i += 3) people.add(new Person(read[i], read[i + 1], read[i + 2]));
        return people;
    }

    /** What the blocked list says when Messenger's own list could not be had. */
    static final String BLOCKED_FAILED = "Could not load the full list from Messenger.";

    /** The blocked people to show, and the quiet line under the note, empty when there is none. */
    static final class Blocked {
        final List<Person> people;
        final String line;

        Blocked(List<Person> people, String line) {
            this.people = people;
            this.line = line;
        }

        /** Whether Messenger's own list is in. */
        boolean full() { return line.isEmpty(); }
    }

    /** A plain decimal ID: digits only, no leading zero, one to nineteen of them. */
    static boolean plainId(String id) {
        if (id == null || id.isEmpty() || id.length() > 19 || id.charAt(0) == '0') return false;
        for (int i = 0; i < id.length(); i++) {
            char c = id.charAt(i);
            if (c < '0' || c > '9') return false;
        }
        return true;
    }

    /**
     * The people saved here as blocked, joined by ID with the pairs of ID and name that Messenger listed (or
     * null when it could not be had, or the pairs are broken). The saved people keep their order, and the name
     * saved here; those only Messenger named follow, in its order. Whoever Messenger listed is marked. A saved
     * list is never made smaller: when Messenger's list fails, the saved people stay and the line says so.
     */
    static Blocked mergeBlocked(List<Person> saved, String[] messenger) {
        if (messenger == null || messenger.length % 2 != 0) return new Blocked(saved, BLOCKED_FAILED);
        java.util.Map<String, String> listed = new java.util.LinkedHashMap<>();
        for (int i = 0; i < messenger.length; i += 2) {
            String id = messenger[i], name = messenger[i + 1] == null ? "" : messenger[i + 1];
            if (!plainId(id)) continue;
            if (!listed.containsKey(id) || listed.get(id).isEmpty()) listed.put(id, name);
        }
        List<Person> out = new ArrayList<>();
        java.util.Set<String> seen = new java.util.HashSet<>();
        for (Person person : saved) {
            if (!seen.add(person.id)) continue;
            boolean also = listed.containsKey(person.id);
            String name = person.name.isEmpty() && also ? listed.get(person.id) : person.name;
            out.add(new Person(person.id, name, person.thread, also));
        }
        for (java.util.Map.Entry<String, String> one : listed.entrySet())
            if (seen.add(one.getKey())) out.add(new Person(one.getKey(), one.getValue(), "", true));
        return new Blocked(out, "");
    }

    /** Messenger's pairs of ID and name without this person, as when they were just unblocked; null stays null. */
    static String[] withoutPerson(String[] messenger, String id) {
        if (messenger == null || messenger.length % 2 != 0) return messenger;
        List<String> kept = new ArrayList<>();
        for (int i = 0; i < messenger.length; i += 2)
            if (!messenger[i].equals(id)) { kept.add(messenger[i]); kept.add(messenger[i + 1]); }
        return kept.toArray(new String[0]);
    }

    /** What the log says about a blocked list: counts only, never an ID or a name. */
    static String blockedCounts(int saved, Blocked blocked) {
        int listed = 0;
        for (Person person : blocked.people) if (person.fromMessenger) listed++;
        return "blocked list saved=" + saved + " messenger=" + (blocked.full() ? String.valueOf(listed) : "failed")
                + " shown=" + blocked.people.size();
    }

    /** Those whose name holds the typed text, ignoring case. All of them while nothing is typed. */
    static List<Person> matching(List<Person> people, String typed) {
        String wanted = typed == null ? "" : typed.trim().toLowerCase(Locale.ROOT);
        List<Person> out = new ArrayList<>();
        for (Person person : people)
            if (person.name.toLowerCase(Locale.ROOT).contains(wanted)) out.add(person);
        return out;
    }
}
