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
        blockedMerge();
        blockedFailure();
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

    private static String ids(List<SavedPeople.Person> people) {
        StringBuilder out = new StringBuilder();
        for (SavedPeople.Person person : people) out.append(person.id).append(person.fromMessenger ? "*" : "").append(' ');
        return out.toString().trim();
    }

    private static void blockedMerge() {
        List<SavedPeople.Person> saved = SavedPeople.parse(new String[] {"8", "Sam Sample", "9", "", "10", "Alex"});
        SavedPeople.Blocked both = SavedPeople.mergeBlocked(saved,
                new String[] {"9", "Kim Sample", "11", "Robin Sample", "8", "Other Sam", "12", ""});
        check(both.full() && both.line.isEmpty(), "no line when Messenger answered");
        check("8* 9* 10 11* 12*".equals(ids(both.people)), "saved first in their order, then Messenger's, who it listed marked: "
                + ids(both.people));
        check(both.people.get(0).name.equals("Sam Sample"), "the saved name stays");
        check(both.people.get(1).name.equals("Kim Sample"), "a name Messenger knows fills a blank one");
        check(both.people.get(3).name.equals("Robin Sample") && both.people.get(3).thread.isEmpty(), "a new person has no chat");
        check(!both.people.get(2).fromMessenger, "someone only saved here is not marked");
        check(both.people.get(4).shown().equals("Name not saved yet"), "a nameless person has a placeholder");
        check(both.people.size() == 5 && saved.size() == 3, "the saved list is not changed");

        SavedPeople.Blocked nobody = SavedPeople.mergeBlocked(saved, new String[0]);
        check(nobody.full() && "8 9 10".equals(ids(nobody.people)), "an empty Messenger list keeps the saved people");
        SavedPeople.Blocked onlyMessenger = SavedPeople.mergeBlocked(new java.util.ArrayList<>(),
                new String[] {"31", "A", "31", "B", "32", "C"});
        check("31* 32*".equals(ids(onlyMessenger.people)) && onlyMessenger.people.get(0).name.equals("A"),
                "a person once, from Messenger alone");
        check("41".equals(ids(SavedPeople.mergeBlocked(new java.util.ArrayList<>(),
                new String[] {"0", "x", "007", "x", "-3", "x", "4a", "x", "", "x", null, "x", "41", "z"}).people).replace("*", "")),
                "only plain decimal IDs");
        check(SavedPeople.plainId("1") && SavedPeople.plainId("9223372036854775807")
                && !SavedPeople.plainId("0") && !SavedPeople.plainId("10000000000000000000")
                && !SavedPeople.plainId(" 5") && !SavedPeople.plainId("\u0665"), "what a plain ID is");
        String[] left = SavedPeople.withoutPerson(new String[] {"8", "A", "9", "B"}, "8");
        check(left.length == 2 && left[0].equals("9") && SavedPeople.withoutPerson(null, "8") == null,
                "an unblocked person leaves Messenger's list");
    }

    private static void blockedFailure() {
        List<SavedPeople.Person> saved = SavedPeople.parse(new String[] {"8", "Sam Sample", "9", "Kim"});
        SavedPeople.Blocked failed = SavedPeople.mergeBlocked(saved, null);
        check("Could not load the full list from Messenger.".equals(failed.line)
                && failed.line.equals(SavedPeople.BLOCKED_FAILED), "the quiet line, word for word");
        check(!failed.full() && failed.people == saved && "8 9".equals(ids(failed.people)), "the saved list is kept as it was");
        check(!SavedPeople.mergeBlocked(saved, new String[] {"8"}).full(), "pairs that do not pair are a failure");
        check(PeopleScreen.BLOCKED_NOTE.startsWith("Only people this app has seen"), "the existing note stays for a failure");
        String line = SavedPeople.blockedCounts(2, failed);
        check("blocked list saved=2 messenger=failed shown=2".equals(line), "failure counts: " + line);
        String ok = SavedPeople.blockedCounts(2, SavedPeople.mergeBlocked(saved, new String[] {"9", "Kim", "12", "Robin"}));
        check("blocked list saved=2 messenger=2 shown=3".equals(ok), "counts: " + ok);
        check(!ok.contains("Kim") && !ok.contains("Robin") && !ok.contains("12"), "the log line names nobody");
    }
}
