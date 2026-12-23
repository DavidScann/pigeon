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

        Person(String id, String name) {
            this.id = id;
            this.name = name;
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

    /** Those whose name holds the typed text, ignoring case. All of them while nothing is typed. */
    static List<Person> matching(List<Person> people, String typed) {
        String wanted = typed == null ? "" : typed.trim().toLowerCase(Locale.ROOT);
        List<Person> out = new ArrayList<>();
        for (Person person : people)
            if (person.name.toLowerCase(Locale.ROOT).contains(wanted)) out.add(person);
        return out;
    }
}
