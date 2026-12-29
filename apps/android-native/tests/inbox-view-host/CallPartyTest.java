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
        check(CallParty.line(new String[]{"31", "1", "32", "0"}, "1:05").equals("3 people · 1:05"), "counted with this side");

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
