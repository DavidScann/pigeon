package org.messengpui.nativeapp;

import java.util.Arrays;
import java.util.List;

/** Which keys the compare keys screen lists for a chat, under which titles. */
public final class CompareKeysTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    /** An encrypted chat of account 7, with members given as id and name. */
    private static ChatManageFlow.Chat chat(String kind, String peer, String... members) {
        String[] head = {"1", kind, "1", "1", "", "0", "0", peer, "0", "0", "", "", "0", "", "0"};
        String[] all = Arrays.copyOf(head, head.length + members.length * 2);
        for (int i = 0; i < members.length; i += 2)
            System.arraycopy(new String[] {members[i], members[i + 1], "", "0"}, 0, all, head.length + i * 2, 4);
        return ChatManageFlow.Chat.parse(all);
    }

    private static String shown(ChatManageFlow.Chat chat, String[] answer) {
        StringBuilder out = new StringBuilder();
        List<CompareKeys.Entry> entries = CompareKeys.entries(chat, "7", answer);
        for (CompareKeys.Entry entry : entries)
            out.append(entry.title).append(entry.key == null ? "" : "=" + entry.key).append('|');
        return out.toString();
    }

    private static void expect(ChatManageFlow.Chat chat, String expected, String... answer) {
        String actual = shown(chat, answer);
        check(expected.equals(actual), actual);
    }

    public static void main(String[] args) {
        ChatManageFlow.Chat direct = chat("15", "8", "7", "Me", "8", "Sam");
        check(Arrays.equals(new String[] {"8", "7"}, CompareKeys.ask(direct, "7")), "asked");
        expect(direct, "Your key=AA|Sam\u2019s key=BB|", "AA", "8", "0", "BB");
        expect(direct, "Your key=AA|Sam\u2019s key 1=BB|Sam\u2019s key 2=CC|Your other device\u2019s key=DD|",
                "AA", "8", "0", "BB", "8", "3", "CC", "7", "0", "DD");
        expect(chat("16", "", "7", "Me", "8", "Sam", "9", ""),
                "Your key=AA|No key is saved for Sam yet.|This person\u2019s key=BB|", "AA", "9", "1", "BB");
        ChatManageFlow.Chat self = chat("15", "", "7", "Me");
        expect(self, "Your key=AA|No key is saved for your other devices yet.|", "AA");
        expect(self, "Your key=AA|Your other device\u2019s key=BB|", "AA", "7", "0", "BB");
        expect(chat("16", ""), "Your key=AA|No key is saved yet.|", "AA");
        expect(direct, "This phone has no encryption key yet.|No key is saved for Sam yet.|", "");
        expect(direct, CompareKeys.FAILED + "|", (String[]) null);

        StringBuilder key = new StringBuilder("00");
        for (int i = 1; i < 32; i++) key.append(" AB");
        String[] rows = CompareKeys.rows(key.toString(), 8).split("\n");
        check(rows.length == 4 && rows[0].equals("00 AB AB AB AB AB AB AB") && rows[3].length() == 23, "rows of 8");
        check(CompareKeys.rows(key.toString(), 4).split("\n").length == 8, "rows of 4");
        check(CompareKeys.rows(key.toString(), 8).replace('\n', ' ').contentEquals(key), "nothing lost");

        List<String> sealed = labels(chat("15", "8", "7", "Me", "8", "Sam"));
        check(sealed.contains(CompareKeys.ENTRY), "offered for an encrypted chat");
        check(labels(chat("16", "", "7", "Me")).contains(CompareKeys.ENTRY), "and for an encrypted group");
        check(labels(self).contains(CompareKeys.ENTRY), "and for the chat with yourself");
        check(!labels(ChatManageFlow.Chat.parse(new String[] {"0", "1", "1", "1", "", "0", "0", "8", "0", "0", "",
                "", "0", "", "0"})).contains(CompareKeys.ENTRY), "not without encryption");
        System.out.println("CompareKeysTest: " + checks + " checks passed");
    }

    private static List<String> labels(ChatManageFlow.Chat chat) {
        List<String> found = new java.util.ArrayList<>();
        for (ChatDetails.Section section : ChatDetails.of(chat, false, "", 0).sections)
            for (ChatDetails.Item item : section.rows) found.add(item.label);
        return found;
    }
}
