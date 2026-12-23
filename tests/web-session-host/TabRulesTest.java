package org.messengpui.nativeapp;

import java.util.List;

/** When the tab bar and the Menu page are there, what the numbers read, and what the Menu page offers. */
public final class TabRulesTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    public static void main(String[] args) {
        check(TabRules.bar(true, false), "under the chat list");
        check(!TabRules.bar(true, true), "not over a search or its keyboard");
        check(!TabRules.bar(false, false) && !TabRules.bar(false, true), "not in a chat, a search or a folder");

        check(TabRules.menu(TabRules.Tab.MENU, true), "Menu where the list is");
        check(!TabRules.menu(TabRules.Tab.MENU, false), "what Menu opened covers it");
        check(!TabRules.menu(TabRules.Tab.CHATS, true), "Chats shows the list");

        check(TabRules.badge(0).isEmpty() && TabRules.badge(-1).isEmpty(), "no number for nothing");
        check("1".equals(TabRules.badge(1)) && "9".equals(TabRules.badge(9)), "the number");
        check("9+".equals(TabRules.badge(10)) && "9+".equals(TabRules.badge(500)), "nine at the most");

        check("Chats, tab 1 of 2".equals(TabRules.spoken(TabRules.Tab.CHATS, 0)), "the first");
        check("Menu, tab 2 of 2".equals(TabRules.spoken(TabRules.Tab.MENU, 0)), "the second");
        check("Chats, tab 1 of 2, 1 unread chat".equals(TabRules.spoken(TabRules.Tab.CHATS, 1)), "one");
        check("Menu, tab 2 of 2, 3 message requests".equals(TabRules.spoken(TabRules.Tab.MENU, 3)), "several");
        check("Menu, tab 2 of 2, more than 9 message requests".equals(TabRules.spoken(TabRules.Tab.MENU, 10)),
                "past nine");

        List<SettingsRows.Section> menu = SettingsRows.menu();
        StringBuilder rows = new StringBuilder();
        for (SettingsRows.Row row : menu.get(0).rows) {
            check(row.enabled && !row.toggle, row.title + " can be pressed");
            rows.append(row.id).append('=').append(row.title).append(';');
        }
        check(menu.size() == 1 && menu.get(0).heading.isEmpty() && rows.toString().equals(
                "REQUESTS=Message requests;ARCHIVED=Archive;SPAM=Spam;SETTINGS=Settings;"), rows.toString());

        SettingsRows.Facts facts = new SettingsRows.Facts();
        facts.lists = facts.switches = facts.account = true;
        for (SettingsRows.Section section : SettingsRows.of(facts))
            for (SettingsRows.Row row : section.rows)
                check(row.id != SettingsRows.Id.REQUESTS && row.id != SettingsRows.Id.SPAM
                        && row.id != SettingsRows.Id.ARCHIVED && row.id != SettingsRows.Id.SETTINGS,
                        "moved to Menu: " + row.title);
        System.out.println("PASS " + checks + " tab rule assertions.");
    }
}
