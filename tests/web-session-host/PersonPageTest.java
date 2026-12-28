package org.messengpui.nativeapp;

import java.util.Arrays;
import java.util.Collections;

/** A person's page: what is listed and where "View profile" leads. All made up. */
public final class PersonPageTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    public static void main(String[] args) {
        PersonPage person = PersonPage.parse(new String[] {"Sample Person", "0", "t1", "Sample group", "t2", ""});
        check(person.groups.size() == 2 && "Group chat".equals(person.groups.get(1).title), "groups");
        check(person.actions("7", true).equals(Arrays.asList("Message", "Audio call", "Video call",
                "Create group chat with Sample Person", "View profile")), "with a saved chat");
        check(person.actions("7", false).equals(Arrays.asList("Message", "View profile")), "from a group only");
        check(PersonPage.parse(new String[] {"", "0"}).actions("7", false)
                .equals(Collections.singletonList("View profile")), "nobody can be looked for without a name");
        check(person.menu(true, false, true).equals(Arrays.asList("Send message", "View profile", "Audio call",
                "Video call", "Block")), "the menu at a picture");
        check(person.menu(true, true, true).equals(Arrays.asList("View profile", "Audio call", "Video call",
                "Block")), "in the chat with them");
        check(person.menu(false, false, false).equals(Arrays.asList("Send message", "View profile")), "no chat yet");
        PersonPage blocked = PersonPage.parse(new String[] {"Sample Person", "1"});
        check(blocked.actions("7", true).equals(Collections.singletonList("View profile")), "blocked");
        check(blocked.menu(true, false, false).equals(Collections.singletonList("View profile")), "the menu of a blocked person");
        check("https://www.facebook.com/profile.php?id=100000000000007"
                .equals(PersonPage.profile("100000000000007")), "the public address");
        check(ChatLinks.allowed(PersonPage.profile("7")), "it opens");
        for (String other : new String[] {null, "", "7&ref=1", "name", "7/../x", "123456789012345678901"}) {
            check(PersonPage.profile(other) == null, "not an account: " + other);
            check(!blocked.actions(other, true).contains("View profile"), "not offered: " + other);
        }
        for (String[] bad : new String[][] {null, {}, {"x"}, {"x", "0", "t"}, {"x", null}}) {
            check(PersonPage.parse(bad) == null, "refused");
        }
        System.out.println("PersonPageTest: " + checks + " checks passed");
    }
}
