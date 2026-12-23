package org.messengpui.nativeapp;

/**
 * When the tab bar and the Menu page are there, and what the bar says. No Android types, so a host
 * test can drive it. Implementation choice: no capture of Messenger's signed-in layout exists.
 */
final class TabRules {
    enum Tab {
        CHATS("Chats"), MENU("Menu");

        final String title;

        Tab(String title) { this.title = title; }
    }

    private TabRules() {}

    /**
     * The bar is under the chat list and the Menu page only.
     *
     * @param chatList the Chats list is on screen: no chat, search of messages or folder
     * @param searching the search box is in use, which is also when the keyboard is up, or holds words
     */
    static boolean bar(boolean chatList, boolean searching) { return chatList && !searching; }

    /** The Menu page stands where the chat list is; what it opens covers it, and Back uncovers it. */
    static boolean menu(Tab chosen, boolean chatList) { return chatList && chosen == Tab.MENU; }

    /** The number on a tab: none for nothing, and no more than "9+". */
    static String badge(int count) { return count <= 0 ? "" : count > 9 ? "9+" : Integer.toString(count); }

    /** What TalkBack says. It adds "selected" itself. */
    static String spoken(Tab tab, int count) {
        String said = tab.title + ", tab " + (tab.ordinal() + 1) + " of " + Tab.values().length;
        if (count <= 0) return said;
        String what = tab == Tab.CHATS ? "unread chat" : "message request";
        return said + ", " + (count > 9 ? "more than 9 " + what + "s" : count + " " + what + (count == 1 ? "" : "s"));
    }
}
