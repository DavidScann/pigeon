package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/** Who "@" can name in a saved chat. No Android types; apart from {@link Mentions} so that needs no chat model. */
final class MentionMembers {
    private MentionMembers() {}

    /**
     * Who a group can name: the other members by their shown name, then everyone in a chat without
     * encryption. Empty for any other chat, so nothing is ever offered there.
     */
    static List<Mentions.Member> of(ChatManageFlow.Chat chat, String account) {
        boolean group = chat != null && (chat.encrypted ? chat.kind == 16 : chat.kind == 2);
        if (!group) return Collections.emptyList();
        List<Mentions.Member> found = new ArrayList<>();
        for (ChatManageFlow.Member member : chat.members) {
            String name = member.shown().trim();
            if (member.id.equals(account) || name.isEmpty()) continue;
            found.add(new Mentions.Member(member.id, name, member.name.trim()));
        }
        if (!chat.encrypted && !found.isEmpty()) found.add(new Mentions.Member(Mentions.EVERYONE_ID, Mentions.EVERYONE, ""));
        return found;
    }
}
