package org.messengpui.nativeapp;

import java.util.List;

/** The account's own link, and the saved people a picker finds. Synthetic IDs and names only. */
public final class PeopleTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    public static void main(String[] args) {
        ownLink();
        savedPeople();
        System.out.println("PeopleTest passed " + checks + " checks");
    }

    private static void ownLink() {
        check("https://m.me/sam.sample1".equals(OwnLink.link("sam.sample1", "7")), "the username where saved");
        for (String unusable : new String[] {null, "", "has space", "a/b", "a?b", "a#b", ".sam", "12345"})
            check("https://m.me/7".equals(OwnLink.link(unusable, "7")), "else the number: " + unusable);
        for (String none : new String[] {null, "", "x", "-1", "7/8"})
            check(OwnLink.link("", none) == null, "no link without a number: " + none);
    }

    private static void savedPeople() {
        List<SavedPeople.Person> people = SavedPeople.parse(new String[] {"8", "Sam Sample", "9", "", "10", "Alex"});
        check(people.size() == 3 && people.get(0).id.equals("8") && people.get(0).shown().equals("Sam Sample")
                && people.get(1).shown().equals("Name not saved yet"), "pairs in their order");
        check(SavedPeople.parse(null).isEmpty() && SavedPeople.parse(new String[] {"8"}).isEmpty(), "malformed");
        List<SavedPeople.Person> restricted = SavedPeople.withChats(new String[] {"8", "Sam Sample", "42", "9", "", ""});
        check(restricted.size() == 2 && restricted.get(0).thread.equals("42") && restricted.get(0).name.equals("Sam Sample")
                && restricted.get(1).thread.isEmpty() && people.get(0).thread.isEmpty(), "with their chats");
        check(SavedPeople.withChats(null).isEmpty() && SavedPeople.withChats(new String[] {"8", "Sam"}).isEmpty(),
                "a short row is nobody");
        check(SavedPeople.matching(people, "").size() == 3 && SavedPeople.matching(people, null).size() == 3
                && SavedPeople.matching(people, "  ").size() == 3, "nothing typed finds all");
        check(SavedPeople.matching(people, " SAMP ").size() == 1
                && SavedPeople.matching(people, "zz").isEmpty(), "by name, ignoring case");
    }
}
