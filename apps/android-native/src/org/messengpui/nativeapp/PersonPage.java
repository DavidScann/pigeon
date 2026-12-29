package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/**
 * What one person's page holds: their saved name, the chat actions that exist, the group chats shared with
 * them that are saved here, and the address of their public profile. No Android types.
 *
 * <p>Implementation choice: the order is this client's own; labels are Messenger's where one fits.
 */
final class PersonPage {
    static final String SEND = "Send message", BLOCK = "Block";
    static final String MESSAGE = "Message", AUDIO = "Audio call", VIDEO = "Video call",
            NEW_GROUP = "Create group chat with ", PROFILE = "View profile",
            PROFILE_NOTE = "Opens on Facebook", GROUPS = "Group chats in common",
            UNNAMED = "Name not saved yet", UNNAMED_GROUP = "Group chat";

    static final class Group {
        final String thread, title;

        private Group(String thread, String title) {
            this.thread = thread;
            this.title = title;
        }
    }

    /** The saved name, or empty. */
    final String name;
    final boolean blocked;
    final List<Group> groups;

    private PersonPage(String name, boolean blocked, List<Group> groups) {
        this.name = name;
        this.blocked = blocked;
        this.groups = groups;
    }

    /** The name, "1" when blocked, then each group's ID and title. Null for anything else. */
    static PersonPage parse(String[] values) {
        if (values == null || values.length < 2 || values.length % 2 != 0) return null;
        for (String value : values) if (value == null) return null;
        List<Group> groups = new ArrayList<>();
        for (int i = 2; i < values.length; i += 2)
            groups.add(new Group(values[i], values[i + 1].isEmpty() ? UNNAMED_GROUP : values[i + 1]));
        return new PersonPage(values[0].trim(), "1".equals(values[1]), Collections.unmodifiableList(groups));
    }

    /** An account number and nothing else: it becomes part of an address. */
    static boolean account(String id) {
        if (id == null || id.isEmpty() || id.length() > 20) return false;
        for (int i = 0; i < id.length(); i++) if (id.charAt(i) < '0' || id.charAt(i) > '9') return false;
        return true;
    }

    /**
     * The person's public profile, by number: a saved username can have passed to someone else. Null for
     * anything that is not a number.
     */
    static String profile(String id) {
        return account(id) ? "https://www.facebook.com/profile.php?id=" + id : null;
    }

    /**
     * The menu at the picture beside someone's message, in Messenger's order. {@code chat} is whether a
     * one-to-one chat is saved, {@code here} whether it is the one on screen, {@code blockable} whether they
     * can be blocked from it.
     */
    List<String> menu(boolean chat, boolean here, boolean blockable) {
        List<String> menu = new ArrayList<>();
        if (!here && reachable(chat)) menu.add(SEND);
        menu.add(PROFILE);
        if (chat && !blocked) Collections.addAll(menu, AUDIO, VIDEO);
        if (blockable) menu.add(BLOCK);
        return menu;
    }

    /** The short menu at their name in a message. Nobody writes to themselves from it. */
    List<String> tagged(boolean chat, boolean self) {
        List<String> menu = new ArrayList<>();
        if (!self && reachable(chat)) menu.add(SEND);
        menu.add(PROFILE);
        return menu;
    }

    /** Whether a message can be written: into the saved chat, or a new one with whoever the name finds. */
    private boolean reachable(boolean chat) { return !blocked && (chat || !name.isEmpty()); }

    /**
     * The actions above the groups, in order. {@code chat} is whether a one-to-one chat is saved. A blocked
     * person is offered their profile alone.
     */
    List<String> actions(String id, boolean chat) {
        List<String> actions = new ArrayList<>();
        if (reachable(chat)) actions.add(MESSAGE);
        if (chat && !blocked) {
            Collections.addAll(actions, AUDIO, VIDEO);
            if (!name.isEmpty()) actions.add(NEW_GROUP + name);
        }
        if (account(id)) actions.add(PROFILE);
        return actions;
    }
}
