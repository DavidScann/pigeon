package org.messengpui.nativeapp;

import java.util.Arrays;
import java.util.List;

/** Who is in the call of a group, and which chats have their call here. */
public final class CallPartyTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    /** As {@code NativeChatManager.infoNative} lays a chat out. */
    private static ChatManageFlow.Chat chat(boolean encrypted, int kind, boolean member, String... members) {
        String[] all = new String[15 + members.length];
        Arrays.fill(all, "");
        all[0] = encrypted ? "1" : "0";
        all[1] = String.valueOf(kind);
        all[2] = member ? "1" : "0";
        all[5] = "0";
        all[6] = "0";
        System.arraycopy(members, 0, all, 15, members.length);
        return ChatManageFlow.Chat.parse(all);
    }

    public static void main(String[] args) {
        ChatManageFlow.Chat group = chat(false, 2, true, "31", "Maya Chen", "", "0", "32", "Morgan Lee", "Mo", "1", "33", "", "", "0");
        check(CallParty.goes(group, false), "the phone key of an ordinary group");
        check(!CallParty.goes(group, true), "not its video key");
        check(!CallParty.goes(chat(false, 2, false), false), "not one that was left");
        check(!CallParty.goes(chat(true, 16, true), false), "not an encrypted group");
        check(!CallParty.goes(chat(false, 1, true), false), "not an ordinary chat between two");
        check(!CallParty.goes(null, false), "not one that is not saved");

        List<CallParty.Guest> here = CallParty.guests(new String[]{"31", "0", "32", "1", "33", "0", "34", "1"}, group);
        String names = "";
        for (CallParty.Guest guest : here) names += guest.id + "=" + guest.name + (guest.muted ? " (muted)" : "") + ";";
        check(names.equals("31=Maya Chen;32=Mo (muted);33=Messenger user;34=Messenger user (muted);"), "nicknames first: " + names);
        check(CallParty.guests(new String[]{"31", "0"}, null).get(0).name.equals("Messenger user"), "while the chat is not read");
        check(CallParty.guests(new String[0], group).isEmpty() && CallParty.guests(null, group).isEmpty(), "nobody else");
        check(CallParty.guests(new String[]{"31", "0", "32"}, group).size() == 1, "half a pair is left out");
        check(CallParty.guests(new String[]{"31", "2"}, group).get(0).ringing, "rung only");
        check(CallParty.alone(null) && CallParty.alone(new String[]{"31", "2"}) && !CallParty.alone(new String[]{"31", "2", "32", "1"}), "alone until one is in it");
        check(java.util.Arrays.equals(CallParty.absent(group, "33", new String[]{"31", "2"}), new String[]{"32"}), "all but this account and who is rung or there");
        check(CallParty.absent(null, "33", null).length == 0, "nobody before the chat is read");
        String[] many = new String[4 * 52];
        java.util.Arrays.fill(many, "0");
        for (int i = 0; i < 52; i++) many[4 * i] = String.valueOf(100 + i);
        check(CallParty.absent(chat(false, 2, true, many), "100", null).length == 0, "nobody where they are too many");

        List<CallParty.Guest> few = CallParty.tiles(CallParty.guests(new String[]{"31", "2", "32", "0"}, group));
        check(few.size() == 2 && few.get(0).id.equals("32") && few.get(1).id.equals("31"), "who is in it comes before who is rung");
        String[] rung = {"1", "2", "2", "2", "3", "0", "4", "2", "5", "1", "6", "2", "7", "2"};
        List<CallParty.Guest> tiles = CallParty.tiles(CallParty.guests(rung, null));
        check(tiles.size() == 3 && tiles.get(2).name.equals("Calling 5 people") && tiles.get(2).more == 5, "many who are rung share a tile");
        String[] only = {"1", "2", "2", "2", "3", "2", "4", "2", "5", "2", "6", "2", "7", "2"};
        check(CallParty.tiles(CallParty.guests(only, null)).isEmpty() && CallParty.waits(only).equals("Calling 7 people"), "many who are rung, and nobody there");
        check(CallParty.waits(null).equals(CallParty.ALONE) && CallParty.waits(new String[]{"1", "2"}).equals(CallParty.RINGS), "nobody, and one who is rung");
        check(CallParty.line(rung, "1:05").equals("3 people · 1:05"), "counted with this side, without who is rung");
        List<CallParty.Guest> all = CallParty.everyone(group, "33", new String[]{"31", "2"});
        check(all.size() == 2 && all.get(0).ringing && !all.get(0).away && all.get(1).id.equals("32") && all.get(1).away, "everyone but this account");
        check(CallParty.known(group, new String[]{"31", "2"}) && !CallParty.known(group, new String[]{"31", "2", "99", "0"}), "one who was added since");
        check(CallParty.everyone(null, "33", null).isEmpty(), "nobody known yet");
        List<CallParty.Guest> named = CallParty.everyone(chat(false, 2, true, "1", "Khang Đào", "", "", "2", "Mo", "", ""), "9", null);
        check(CallParty.found(named, " dao ").size() == 1 && CallParty.found(named, "").size() == 2 && CallParty.found(named, "zed").isEmpty(), "found without the marks");

        for (int count = 1; count <= 60; count++) for (int[] room : new int[][]{{388, 560}, {850, 190}, {388, 200}, {300, 80}}) {
            TileMath at = TileMath.lay(count, room[0], room[1], 8, 112);
            boolean fits = at.edges.length == 4 * count;
            for (int i = 0; i < count; i++) {
                int[] e = at.edges;
                int o = 4 * i;
                fits &= e[o] >= 0 && e[o + 2] <= room[0] && e[o + 3] <= at.height && e[o + 2] - e[o] >= 112 && e[o + 3] - e[o + 1] >= 112;
                for (int j = 0; j < i; j++) fits &= e[o] >= e[4 * j + 2] || e[4 * j] >= e[o + 2] || e[o + 1] >= e[4 * j + 3] || e[4 * j + 1] >= e[o + 3];
            }
            check(fits, count + " tiles in " + room[0] + " x " + room[1]);
        }
        check(TileMath.lay(2, 388, 560, 8, 112).columns == 1 && TileMath.lay(2, 850, 190, 8, 112).columns == 2, "two are above or beside each other");
        check(TileMath.lay(4, 388, 560, 8, 112).columns == 2 && TileMath.lay(6, 388, 560, 8, 112).height <= 560, "six without scrolling");
        check(TileMath.lay(40, 388, 560, 8, 112).height > 560, "forty are scrolled");
        System.out.println("CallPartyTest: " + checks + " checks passed");
    }
}
