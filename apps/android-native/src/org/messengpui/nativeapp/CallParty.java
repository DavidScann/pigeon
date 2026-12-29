package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;

/** Who is in the call of a group, and which chats have one that this app carries. No Android types. */
final class CallParty {
    /** Where the time would stand, while nobody else is in it. */
    static final String ALONE = "Waiting for others to join", RINGS = "Calling…";
    static final String UNKNOWN = "Messenger user";

    static final class Guest {
        final String id, name;
        final boolean muted;
        /** Rung, but not in it yet. */
        final boolean ringing;
        /** Neither in it nor rung. */
        final boolean away;
        /** For how many people it stands, where it has no id. */
        final int more;
        Guest(String id, String name, boolean muted, boolean ringing) { this(id, name, muted, ringing, false, 0); }
        private Guest(String id, String name, boolean muted, boolean ringing, boolean away, int more) {
            this.id = id;
            this.name = name;
            this.muted = muted;
            this.ringing = ringing;
            this.away = away;
            this.more = more;
        }
    }

    /** So many people can be rung for one call. */
    private static final int MOST = 50;
    /** With more tiles than this, all who are only rung share one. */
    private static final int ROOMY = 6;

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
            all.add(new Guest(said[i], chat == null ? UNKNOWN : named(chat.member(said[i])), "1".equals(said[i + 1]), "2".equals(said[i + 1])));
        }
        return all;
    }

    /** Whether the saved group has all of them. */
    static boolean known(ChatManageFlow.Chat chat, String[] said) {
        java.util.Set<String> ids = new java.util.HashSet<>();
        for (ChatManageFlow.Member member : chat.members) ids.add(member.id);
        for (int i = 0; i + 1 < said.length; i += 2) if (!ids.contains(said[i])) return false;
        return true;
    }

    private static String named(ChatManageFlow.Member member) {
        String name = member.shown().trim();
        return name.isEmpty() ? UNKNOWN : name;
    }

    /** One for each tile: who is in it comes before who is rung. */
    static List<Guest> tiles(List<Guest> guests) {
        List<Guest> all = new ArrayList<>(), rung = new ArrayList<>();
        for (Guest guest : guests) (guest.ringing ? rung : all).add(guest);
        // Before anyone is there, that is said under the group's name.
        if (guests.size() > ROOMY && all.isEmpty()) return all;
        if (guests.size() > ROOMY && rung.size() > 1) all.add(new Guest("", calling(rung.size()), false, true, false, rung.size()));
        else all.addAll(rung);
        return all;
    }

    /** The whole group without this account: who is in the call, who is rung, then the others by name. */
    static List<Guest> everyone(ChatManageFlow.Chat chat, String account, String[] said) {
        List<Guest> all = new ArrayList<>(), rung = new ArrayList<>(), away = new ArrayList<>();
        java.util.Set<String> here = new java.util.HashSet<>();
        for (Guest guest : guests(said, chat)) { here.add(guest.id); (guest.ringing ? rung : all).add(guest); }
        if (chat != null) for (ChatManageFlow.Member member : chat.members)
            if (!member.id.equals(account) && !here.contains(member.id)) away.add(new Guest(member.id, named(member), false, false, true, 0));
        away.sort((one, other) -> one.name.compareToIgnoreCase(other.name));
        all.addAll(rung);
        all.addAll(away);
        return all;
    }

    /** Those whose name has these words in it. */
    static List<Guest> found(List<Guest> people, String query) {
        String words = bare(query);
        if (words.isEmpty()) return people;
        List<Guest> all = new ArrayList<>();
        for (Guest guest : people) if (bare(guest.name).contains(words)) all.add(guest);
        return all;
    }

    /** Small letters without their marks. */
    private static String bare(String words) {
        return java.text.Normalizer.normalize(words.trim().toLowerCase(java.util.Locale.ROOT), java.text.Normalizer.Form.NFD).replaceAll("\\p{M}+", "").replace('đ', 'd');
    }

    private static String calling(int people) { return "Calling " + people + " people"; }

    /** While nobody else is in it. */
    static String waits(String[] said) { return said == null || said.length == 0 ? ALONE : said.length == 2 ? RINGS : calling(said.length / 2); }

    /** Over the tiles: how many are in it with this side, and for how long. */
    static String line(String[] said, String length) {
        int here = 1;
        for (int i = 1; said != null && i < said.length; i += 2) if (!"2".equals(said[i])) here++;
        return here + " people · " + length;
    }

    /** Whether nobody else is in it yet. */
    static boolean alone(String[] said) {
        for (int i = 1; said != null && i < said.length; i += 2) if (!"2".equals(said[i])) return false;
        return true;
    }

    /** Whom "Ring everyone" rings: the members who are neither in it nor rung. Nobody where they are too many. */
    static String[] absent(ChatManageFlow.Chat chat, String account, String[] said) {
        List<String> all = new ArrayList<>();
        if (chat != null) for (ChatManageFlow.Member member : chat.members) if (!member.id.equals(account)) all.add(member.id);
        for (int i = 0; said != null && i + 1 < said.length; i += 2) all.remove(said[i]);
        return all.size() > MOST ? new String[0] : all.toArray(new String[0]);
    }
}
