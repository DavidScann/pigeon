package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;

/** What the compare keys screen lists, and in which order. No Android types, so a host test can drive it. */
final class CompareKeys {
    static final String ENTRY = "Verify end-to-end encryption", ENTRY_NOTE = "Compare keys";
    static final String EXPLAIN =
            "You can compare keys to check messages and calls are secured with end-to-end encryption.";
    static final String YOURS = "Your key";
    static final String NO_OWN = "This phone has no encryption key yet.";
    static final String NONE_SAVED = "No key is saved yet.";
    static final String FAILED = "Couldn\u2019t read the saved keys.";

    /** A key under its title, or a line saying why there is none. */
    static final class Entry {
        final String title;
        /** Upper-case hex bytes with spaces, or null when {@link #title} is all there is to say. */
        final String key;

        private Entry(String title, String key) {
            this.title = title;
            this.key = key;
        }
    }

    private CompareKeys() {}

    /** Whose keys to ask for: every other member, then the account for its other devices. */
    static String[] ask(ChatManageFlow.Chat chat, String account) {
        List<String> ids = new ArrayList<>();
        for (ChatManageFlow.Member member : chat.members)
            if (!member.id.equals(account) && !ids.contains(member.id)) ids.add(member.id);
        if (!chat.peer.isEmpty() && !chat.peer.equals(account) && !ids.contains(chat.peer)) ids.add(chat.peer);
        ids.add(account);
        return ids.toArray(new String[0]);
    }

    /** @param answer what {@link NativeCompareKeys#keysNative} gave for {@link #ask} */
    static List<Entry> entries(ChatManageFlow.Chat chat, String account, String[] answer) {
        List<Entry> out = new ArrayList<>();
        if (answer == null || answer.length % 3 != 1) {
            out.add(new Entry(FAILED, null));
            return out;
        }
        out.add(answer[0].isEmpty() ? new Entry(NO_OWN, null) : new Entry(YOURS, answer[0]));
        String[] ids = ask(chat, account);
        // The chat with yourself is a one-to-one whose saved member list holds nobody else.
        boolean self = chat.kind == 15 && chat.listed && ids.length == 1;
        if (ids.length == 1 && !self) out.add(new Entry(NONE_SAVED, null));
        for (String id : ids) {
            List<String> keys = new ArrayList<>();
            for (int i = 1; i < answer.length; i += 3) if (answer[i].equals(id)) keys.add(answer[i + 2]);
            boolean own = id.equals(account);
            String name = chat.member(id).shown();
            if (name.isEmpty() && id.equals(chat.peer)) name = chat.shownName();
            if (name.isEmpty()) name = "This person";
            if (keys.isEmpty()) {
                // Our other devices matter only where they are all there is to compare with.
                if (!own) out.add(new Entry("No key is saved for " + name + " yet.", null));
                else if (self) out.add(new Entry("No key is saved for your other devices yet.", null));
                continue;
            }
            String title = own ? "Your other device\u2019s key" : name + "\u2019s key";
            for (int i = 0; i < keys.size(); i++)
                out.add(new Entry(keys.size() == 1 ? title : title + " " + (i + 1), keys.get(i)));
        }
        return out;
    }

    /** The key cut into rows of {@code perRow} bytes, which line up in a fixed-width type. */
    static String rows(String key, int perRow) {
        StringBuilder out = new StringBuilder();
        String[] bytes = key.split(" ");
        for (int i = 0; i < bytes.length; i++) {
            if (i > 0) out.append(i % perRow == 0 ? '\n' : ' ');
            out.append(bytes[i]);
        }
        return out.toString();
    }
}
