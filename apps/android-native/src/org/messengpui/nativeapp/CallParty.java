package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;

/** Who is in the call of a group, and which chats have one that this app carries. No Android types. */
final class CallParty {
    /** Where the time would stand, while nobody else is in it. */
    static final String ALONE = "Waiting for others to join";
    static final String UNKNOWN = "Messenger user";

    static final class Guest {
        final String id, name;
        final boolean muted;
        Guest(String id, String name, boolean muted) { this.id = id; this.name = name; this.muted = muted; }
    }

    private CallParty() {}

    /** Whether this key of a chat goes into a call here: the phone key of an ordinary group that the account is in. */
    static boolean goes(ChatManageFlow.Chat chat, boolean video) { return !video && chat != null && chat.inGroup(); }

    /**
     * @param said as {@code NativeCallLine.peopleNative} has them, or null
     * @param chat the saved group, which names them, or null while it is not read
     */
    static List<Guest> guests(String[] said, ChatManageFlow.Chat chat) {
        List<Guest> all = new ArrayList<>();
        for (int i = 0; said != null && i + 1 < said.length; i += 2) {
            String name = chat == null ? "" : chat.member(said[i]).shown().trim();
            all.add(new Guest(said[i], name.isEmpty() ? UNKNOWN : name, "1".equals(said[i + 1])));
        }
        return all;
    }

    /** Over the tiles: how many are in it with this side, and for how long. */
    static String line(String[] said, String length) { return 1 + (said == null ? 0 : said.length / 2) + " people · " + length; }
}
