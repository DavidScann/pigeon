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
        System.out.println("CallPartyTest: " + checks + " checks passed");
    }
}
