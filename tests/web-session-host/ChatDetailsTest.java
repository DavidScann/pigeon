package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.EnumMap;
import java.util.List;
import java.util.function.Consumer;
import java.util.function.LongConsumer;

/**
 * What a chat's details screen and list menu offer, in which order and under which labels, for every
 * kind of chat; and that nothing offered can leave the device while sending is off.
 */
public final class ChatDetailsTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static final long NOW = 1_000_000;
    private static final String THUMB = "\uD83D\uDC4D";

    private static ChatManageFlow.Chat chat(String encrypted, String kind, String member, String listed,
            String folder, String peer, String blocked, String muteUntil) {
        return ChatManageFlow.Chat.parse(new String[] {encrypted, kind, member, listed, "Synthetic", muteUntil,
                folder, peer, blocked, "0", "", "", "0", "13 14 16 19 20", "0", "7", "", "", "0", "8", "Sam Sample", "", "0"});
    }

    private static ChatManageFlow.Chat direct() { return chat("0", "1", "1", "1", "0", "8", "0", "0"); }

    private static ChatManageFlow.Chat group() { return chat("0", "2", "1", "1", "0", "", "0", "0"); }

    private static ChatDetails of(ChatManageFlow.Chat chat) { return ChatDetails.of(chat, false, THUMB, NOW); }

    private static List<String> labels(List<ChatDetails.Item> items) {
        List<String> found = new ArrayList<>();
        for (ChatDetails.Item item : items) found.add(item.label);
        return found;
    }

    private static String layout(ChatDetails details) {
        StringBuilder out = new StringBuilder(String.join(" | ", labels(details.buttons)));
        for (ChatDetails.Section section : details.sections)
            out.append('\n').append(section.heading).append(": ").append(String.join(" | ", labels(section.rows)));
        return out.toString();
    }

    private static final String BUTTONS = "Audio call | Video call | Mute | Search";
    private static final String LOOK = "\nCustomization: Theme | Quick reaction";
    private static final String MEDIA = "View media, files & links";
    private static final String PINNED = MEDIA + " | Pinned messages";
    private static final String KEYS = "Verify end-to-end encryption";
    private static final String CALLS = "Open Meta\u2019s Messenger for calls";
    private static final String GROUPED = "Profile | Create group chat with Sam Sample | ";

    private static void expect(ChatManageFlow.Chat chat, String expected, String label) {
        String actual = layout(of(chat));
        check(expected.equals(actual), label + ": " + actual);
    }

    private static void eachKindInOrder() {
        expect(direct(), BUTTONS + LOOK + " | Nicknames\nChat info: " + GROUPED + PINNED
                + "\nPrivacy & support: " + CALLS + " | Archive | Restrict | Block | Delete chat", "one to one");
        expect(group(), BUTTONS + LOOK
                + "\nChat info: Members | Edit group name | Change group photo | Create poll | " + PINNED
                + "\nPrivacy & support: " + CALLS + " | Archive | Delete chat | Leave group", "group");
        expect(chat("0", "2", "1", "1", "3", "", "0", "0"), BUTTONS + LOOK
                + "\nChat info: Members | Edit group name | Change group photo | Create poll | " + PINNED
                + "\nPrivacy & support: " + CALLS + " | Unarchive | Delete chat | Leave group", "an archived group");
        expect(chat("0", "2", "0", "1", "0", "", "0", "0"), BUTTONS + LOOK + "\nChat info: " + PINNED
                + "\nPrivacy & support: " + CALLS + " | Archive | Delete chat", "a left group");
        for (String kind : new String[] {"15", "16"}) {
            String peer = kind.equals("15") ? "8" : "";
            String own = kind.equals("16") ? "Members | Edit group name | Change group photo | " : "";
            if (kind.equals("15")) own = GROUPED;
            expect(chat("1", kind, "1", "1", "0", peer, "0", "0"), BUTTONS + LOOK
                    + (peer.isEmpty() ? "" : " | Nicknames") + "\nChat info: " + own + PINNED
                    + "\nPrivacy & support: " + KEYS + " | " + CALLS + " | Archive" + (peer.isEmpty() ? " | Delete chat | Leave group" : " | Restrict | Block | Delete chat"),
                    "encrypted " + kind);
        }
        expect(chat("0", "1", "1", "1", "1", "8", "0", "0"), BUTTONS + LOOK + "\nChat info: " + MEDIA
                + "\nPrivacy & support: Accept request | " + CALLS + " | Block | Delete chat", "a request");
        expect(chat("0", "1", "1", "1", "2", "8", "1", "0"), BUTTONS + LOOK + "\nChat info: " + MEDIA
                + "\nPrivacy & support: Accept request | " + CALLS + " | Unblock | Delete chat", "blocked spam");
        expect(chat("0", "1", "1", "1", "4", "8", "0", "0"), BUTTONS + LOOK + "\nChat info: " + MEDIA
                + "\nPrivacy & support: " + CALLS + " | Block | Delete chat", "a hidden chat");
        expect(chat("1", "15", "1", "1", "1", "8", "0", "0"), BUTTONS + LOOK + "\nChat info: " + MEDIA
                + "\nPrivacy & support: Accept request | " + CALLS + " | Block | Delete chat", "an encrypted request");
        expect(chat("0", "1", "1", "1", "0", "8", "1", "0"), BUTTONS + LOOK + " | Nicknames\nChat info: " + "Profile | " + PINNED
                + "\nPrivacy & support: " + CALLS + " | Archive | Unblock | Delete chat", "a blocked person");
        expect(null, BUTTONS + LOOK + "\nChat info: " + MEDIA + "\nPrivacy & support: " + CALLS, "unreadable");
        expect(chat("0", "3", "1", "1", "0", "", "0", "0"), BUTTONS + LOOK + "\nChat info: " + MEDIA
                + "\nPrivacy & support: " + CALLS, "an unknown kind");
    }

    /** Everything a list of rows can do, with the choices of a two-version row in place of the row. */
    private static List<ChatDetails.Item> leaves(List<ChatDetails.Item> items) {
        List<ChatDetails.Item> found = new ArrayList<>();
        for (ChatDetails.Item item : items) {
            if (item.action == null) {
                check(item.choices.size() == 2 && item.option == null, "two versions to choose from");
                found.addAll(item.choices);
            } else {
                check(item.choices.isEmpty(), "a single version acts at once");
                found.add(item);
            }
        }
        return found;
    }

    private static List<ChatDetails.Item> all(ChatDetails details) {
        List<ChatDetails.Item> rows = new ArrayList<>(details.buttons);
        for (ChatDetails.Section section : details.sections) rows.addAll(section.rows);
        return leaves(rows);
    }

    private static final class Port implements ChatManageFlow.Port, ChatManageFlow.Screen, NewMessageFlow.Timer {
        boolean sending;
        int sent;
        public boolean online() { return true; }
        public boolean sendingAllowed() { return sending; }
        public void request(ChatManageFlow.Command command, LongConsumer done) { sent++; }
        public void removeSealed(ChatManageFlow.Command command, LongConsumer done) {}
        public String state(long request) { return "sent"; }
        public String created(long request) { return null; }
        public void saved(String thread, Consumer<Boolean> done) {}
        public void confirm(ChatManageFlow.Command command, Runnable yes, Runnable no) { yes.run(); }
        public void status(String text) {}
        public void finished(ChatManageFlow.Command command, ChatManageFlow.Outcome outcome, String opened) {}
        public long now() { return 0; }
        public void post(Runnable task, long delay) {}
        public void cancel(Runnable task) {}
    }

    private static ChatManageFlow.Command command(ChatManageFlow.Option option) {
        switch (option) {
            case MEMBERS: return ChatManageFlow.Command.remove("42", "8", "Sam");
            case RENAME: return ChatManageFlow.Command.rename("42", "Trip");
            case PHOTO: return ChatManageFlow.Command.photo("42", new byte[] {1});
            case NICKNAMES: return ChatManageFlow.Command.nickname("42", "8", "S", "Sam");
            case QUICK_EMOJI: return ChatManageFlow.Command.quickEmoji("42", THUMB);
            case THEME: return ChatManageFlow.Command.theme("42", "1");
            case MUTE: return ChatManageFlow.Command.mute("42", 0);
            case LEAVE: return ChatManageFlow.Command.leave("42");
            case DELETE: return ChatManageFlow.Command.delete("42", false, true);
            case ARCHIVE: return ChatManageFlow.Command.archive("42");
            case UNARCHIVE: return ChatManageFlow.Command.unarchive("42");
            case ACCEPT: return ChatManageFlow.Command.accept("42");
            case APPROVAL: return ChatManageFlow.Command.approval("42", true);
            case RESET_INVITE: return ChatManageFlow.Command.resetInvite("42");
            case BLOCK: return ChatManageFlow.Command.block("42", "Sam");
            default: return ChatManageFlow.Command.unblock("42");
        }
    }

    private static List<ChatManageFlow.Option> sorted(List<ChatManageFlow.Option> options) {
        List<ChatManageFlow.Option> out = new ArrayList<>(options);
        java.util.Collections.sort(out);
        return out;
    }

    /** Every saved shape of a chat: nothing is lost, nothing is added, and the limits are stated. */
    private static void everyChatKeepsItsOptions() {
        int shapes = 0;
        for (String encrypted : new String[] {"0", "1"})
        for (String kind : new String[] {"1", "2", "3", "15", "16"})
        for (String member : new String[] {"0", "1"})
        for (String listed : new String[] {"0", "1"})
        for (String folder : new String[] {"0", "1", "2", "3", "4"})
        for (String peer : new String[] {"", "8"})
        for (String blocked : new String[] {"0", "1"}) {
            ChatManageFlow.Chat chat = chat(encrypted, kind, member, listed, folder, peer, blocked, "0");
            String shape = Arrays.asList(encrypted, kind, member, listed, folder, peer, blocked).toString();
            shapes++;
            List<ChatManageFlow.Option> today = ChatManageFlow.options(chat), offered = new ArrayList<>();
            EnumMap<ChatDetails.Action, Integer> local = new EnumMap<>(ChatDetails.Action.class);
            ChatDetails details = of(chat);
            for (ChatDetails.Item item : all(details)) {
                check((item.action == ChatDetails.Action.MANAGE) == (item.option != null), "only one kind sends");
                if (item.option != null) offered.add(item.option);
                else local.merge(item.action, 1, Integer::sum);
                boolean harmful = item.option == ChatManageFlow.Option.BLOCK
                        || item.option == ChatManageFlow.Option.DELETE || item.option == ChatManageFlow.Option.LEAVE;
                check(item.danger == harmful, "danger color for " + item.label);
            }
            // The sheet of themes says itself whether one can be chosen for everyone.
            today.remove(ChatManageFlow.Option.THEME);
            check(sorted(offered).equals(sorted(today)), "the same account choices as the old menu " + shape);
            EnumMap<ChatDetails.Action, Integer> expected = new EnumMap<>(ChatDetails.Action.class);
            for (ChatDetails.Action action : new ChatDetails.Action[] {ChatDetails.Action.AUDIO_CALL,
                    ChatDetails.Action.VIDEO_CALL, ChatDetails.Action.SEARCH, ChatDetails.Action.MEDIA,
                    ChatDetails.Action.MESSENGER, ChatDetails.Action.DEVICE_MUTE,
                    ChatDetails.Action.THEME, ChatDetails.Action.DEVICE_EMOJI}) expected.put(action, 1);
            if (chat.inGroup() && !chat.held()) expected.put(ChatDetails.Action.POLL, 1);
            if (chat.known() && !chat.held()) expected.put(ChatDetails.Action.PINNED, 1);
            if (chat.encrypted && chat.known() && !chat.held()) expected.put(ChatDetails.Action.KEYS, 1);
            // A group with this person: only from a one-to-one that is neither held nor blocked.
            if (chat.known() && (kind.equals("1") || kind.equals("15")) && peer.equals("8") && !chat.held()
                    && !chat.blocked) expected.put(ChatDetails.Action.NEW_GROUP, 1);
            // The other person's page: from a known one-to-one that is not held.
            if (chat.known() && (chat.kind == 1 || chat.kind == 15) && chat.peer.equals("8") && !chat.held())
                expected.put(ChatDetails.Action.PERSON, 1);
            check(expected.equals(local), "the same device choices as the old menu " + shape);
            for (ChatDetails.Section section : details.sections) check(!section.rows.isEmpty(), "no empty heading");
            for (ChatDetails.Section section : details.sections)
                for (ChatDetails.Item row : section.rows) {
                    if (row.id != ChatDetails.Id.QUICK_REACTION) continue;
                    check(row.note.endsWith(ChatDetails.THIS_DEVICE) == (row.action != null),
                            "the row says whom it affects " + shape);
                }

            List<ChatDetails.Item> menu = ChatDetails.menu(chat, false, false, NOW);
            check(menu.get(menu.size() - 1).action == ChatDetails.Action.DETAILS
                    && "Chat info".equals(menu.get(menu.size() - 1).label), "the menu leads to the details");
            List<ChatManageFlow.Option> listed1 = new ArrayList<>(), wanted = new ArrayList<>(today);
            for (ChatDetails.Item item : leaves(menu)) if (item.option != null) listed1.add(item.option);
            wanted.retainAll(Arrays.asList(ChatManageFlow.Option.MUTE, ChatManageFlow.Option.ACCEPT,
                    ChatManageFlow.Option.BLOCK, ChatManageFlow.Option.UNBLOCK, ChatManageFlow.Option.DELETE,
                    ChatManageFlow.Option.RESTRICT, ChatManageFlow.Option.UNRESTRICT,
                    ChatManageFlow.Option.LEAVE, ChatManageFlow.Option.ARCHIVE, ChatManageFlow.Option.UNARCHIVE));
            check(sorted(listed1).equals(sorted(wanted)), "the menu holds only list actions " + shape);
            // What a row's swipe actions reach: an archive act only ever an archive, never a delete.
            for (SwipeRow.Act act : SwipeRow.Act.values()) {
                for (boolean marked : new boolean[] {false, true}) {
                    ChatDetails.Item found = ChatDetails.of(ChatDetails.menu(chat, false, marked, NOW, true),
                            act.item, act.option);
                    boolean deletes = found != null && found.option == ChatManageFlow.Option.DELETE;
                    check(!deletes || act == SwipeRow.Act.DELETE, "only the delete act deletes " + act + shape);
                    if (act == SwipeRow.Act.ARCHIVE)
                        check(found == null ? !today.contains(ChatManageFlow.Option.ARCHIVE)
                                : found.option == ChatManageFlow.Option.ARCHIVE, "archive " + shape);
                    if (act == SwipeRow.Act.UNARCHIVE)
                        check(found == null ? !today.contains(ChatManageFlow.Option.UNARCHIVE)
                                : found.option == ChatManageFlow.Option.UNARCHIVE, "unarchive " + shape);
                }
            }
            // With sending on, the mark says it reaches the account only where it does.
            if (chat != null && !chat.held()) check(ChatDetails.menu(chat, false, false, NOW, true).get(1).label
                    .equals(chat.known() && !chat.restricted
                            ? ChatDetails.MARK_UNREAD_ACCOUNT : ChatDetails.MARK_UNREAD),
                    "how far the mark reaches " + shape);
            // One entry turns the unread mark on or off, in every chat that is not held or unreadable.
            List<ChatDetails.Item> unreadMenu = ChatDetails.menu(chat, false, true, NOW);
            List<ChatDetails.Action> offeredMarks = new ArrayList<>(), unreadMarks = new ArrayList<>();
            for (ChatDetails.Item item : leaves(menu)) if (item.id == ChatDetails.Id.MARK) offeredMarks.add(item.action);
            for (ChatDetails.Item item : leaves(unreadMenu)) if (item.id == ChatDetails.Id.MARK) unreadMarks.add(item.action);
            boolean markable = chat != null && !chat.held();
            check(offeredMarks.equals(markable ? Arrays.asList(ChatDetails.Action.MARK_UNREAD)
                    : new ArrayList<ChatDetails.Action>()), "mark unread " + shape);
            check(unreadMarks.equals(markable ? Arrays.asList(ChatDetails.Action.MARK_READ)
                    : new ArrayList<ChatDetails.Action>()), "mark read " + shape);
            if (markable) check(menu.get(1).label.endsWith("on this device only")
                    && "Mark as read".equals(unreadMenu.get(1).label), "the mark says where it is kept " + shape);

            // The rows do not depend on the switch; what a tap would send does.
            for (boolean sending : new boolean[] {false, true}) {
                for (ChatDetails.Item item : all(details)) {
                    if (item.option == null) continue;
                    Port port = new Port();
                    port.sending = sending;
                    new ChatManageFlow(port, port, port).start(command(item.option), null);
                    check(port.sent == (sending ? 1 : 0), "sending " + sending + " for " + item.label);
                }
            }
        }
        check(shapes == 800, "every shape");
    }

    /** A plain group as account 7 sees it, with the given facts. */
    private static ChatManageFlow.Chat facts(String kind, String member, String folder, String admin,
            String invite, String approval, String disappearing) {
        return ChatManageFlow.Chat.parse(new String[] {kind.equals("16") ? "1" : "0", kind, member, "1",
                "Synthetic", "0", folder, "", "0", admin, invite, approval, disappearing, "13 14 16 19 20", "0", "7", "", "", admin});
    }

    private static void factsAreShownOnlyWhereTheyHold() {
        String link = "https://example.org/j/abc";
        ChatDetails.Id[] rows = {ChatDetails.Id.INVITE_COPY, ChatDetails.Id.INVITE_SHARE, ChatDetails.Id.INVITE_QR};
        ChatDetails member = of(facts("2", "1", "0", "0", link, "1", "0"));
        for (ChatDetails.Id id : rows)
            check(row(member, id) != null && row(member, id).option == null, "a member reads the link " + id);
        check(link.equals(row(member, ChatDetails.Id.INVITE_COPY).note), "the link is shown");
        check(row(member, ChatDetails.Id.APPROVAL) == null, "only an admin switches approval");
        check(member.notices.equals(Arrays.asList(ChatDetails.APPROVAL_ON)), "approval is said");
        for (ChatManageFlow.Chat without : new ChatManageFlow.Chat[] {facts("2", "1", "0", "0", "", "", "0"),
                facts("2", "0", "0", "0", link, "1", "0"), facts("2", "1", "1", "0", link, "1", "1"),
                facts("1", "1", "0", "0", link, "1", "0")}) {
            for (ChatDetails.Id id : rows) check(row(of(without), id) == null, "no link to show " + id);
            check(of(without).notices.isEmpty(), "nothing is claimed");
        }
        for (String on : new String[] {"0", "1"}) {
            ChatDetails.Item toggle = row(of(facts("2", "1", "0", "1", "", on, "0")), ChatDetails.Id.APPROVAL);
            check(toggle != null && toggle.option == ChatManageFlow.Option.APPROVAL && !toggle.danger
                    && toggle.checked == on.equals("1"), "the switch shows the saved setting " + on);
        }
        for (String unsure : new String[] {"", "2", "true"}) {
            ChatDetails unknown = of(facts("2", "1", "0", "1", "", unsure, "0"));
            check(row(unknown, ChatDetails.Id.APPROVAL) == null && unknown.notices.isEmpty(), "unknown setting");
        }
        check(row(of(facts("16", "1", "0", "1", "", "0", "0")), ChatDetails.Id.APPROVAL) == null
                && of(facts("16", "1", "0", "1", "", "1", "1")).notices.isEmpty(), "plain chats only");
        check(of(facts("2", "1", "0", "0", "", "1", "1")).notices
                .equals(Arrays.asList(ChatDetails.APPROVAL_ON, ChatDetails.DISAPPEARING_ON)), "both");
        check(of(chat("0", "1", "1", "1", "0", "8", "0", "0")).notices.isEmpty(), "quiet by default");
    }

    private static void resetLinkIsForAnAdmin() {
        String link = "https://example.org/j/abc";
        ChatDetails.Local on = new ChatDetails.Local(false, true, false, false);
        ChatDetails.Local off = new ChatDetails.Local(false, false, false, false);
        ChatDetails.Item reset = row(ChatDetails.of(facts("2", "1", "0", "1", link, "0", "0"), false, THUMB, NOW, on),
                ChatDetails.Id.INVITE_RESET);
        check(reset != null && ChatDetails.RESET_LINK.equals(reset.label) && "Reset link".equals(reset.label)
                && reset.action == ChatDetails.Action.MANAGE && reset.option == ChatManageFlow.Option.RESET_INVITE
                && !reset.danger && reset.checked == null, "a row that asks first");
        // Under the link and its other rows, in the same section.
        for (ChatDetails.Section section : ChatDetails.of(facts("2", "1", "0", "1", link, "0", "0"), false, THUMB,
                NOW, on).sections) {
            List<ChatDetails.Id> ids = new ArrayList<>();
            for (ChatDetails.Item item : section.rows) ids.add(item.id);
            if (!ids.contains(ChatDetails.Id.INVITE_RESET)) continue;
            check(ids.indexOf(ChatDetails.Id.INVITE_RESET) == ids.indexOf(ChatDetails.Id.INVITE_QR) + 1,
                    "right under the link rows");
        }
        check(row(ChatDetails.of(facts("2", "1", "0", "1", link, "0", "0"), false, THUMB, NOW, off),
                ChatDetails.Id.INVITE_RESET) != null, "shown with sending off, as the other admin rows");
        check(row(of(facts("2", "1", "0", "1", link, "0", "0")), ChatDetails.Id.INVITE_RESET) != null,
                "shown when the switch is not known");
        ChatManageFlow.Chat[] none = {facts("2", "1", "0", "0", link, "0", "0"), facts("2", "1", "0", "1", "", "0", "0"),
                facts("2", "0", "0", "1", link, "0", "0"), facts("2", "1", "1", "1", link, "0", "0"),
                facts("1", "1", "0", "1", link, "0", "0"), facts("16", "1", "0", "1", link, "0", "0")};
        for (ChatManageFlow.Chat chat : none)
            check(row(ChatDetails.of(chat, false, THUMB, NOW, on), ChatDetails.Id.INVITE_RESET) == null,
                    "only an admin of a plain group that has a link");
        // The link rows themselves are unchanged by it.
        ChatDetails.Item copy = row(ChatDetails.of(facts("2", "1", "0", "1", link, "0", "0"), false, THUMB, NOW, on),
                ChatDetails.Id.INVITE_COPY);
        check(copy != null && link.equals(copy.note) && copy.option == null, "the link is still shown and copied");
        // Tapping it sends only while the switch is on, and only after the question.
        for (boolean sending : new boolean[] {false, true}) {
            Port port = new Port();
            port.sending = sending;
            new ChatManageFlow(port, port, port).start(command(ChatManageFlow.Option.RESET_INVITE), null);
            check(port.sent == (sending ? 1 : 0), "sending " + sending + " for the reset");
        }
    }

    private static ChatDetails.Item row(ChatDetails details, ChatDetails.Id id) {
        for (ChatDetails.Item item : details.buttons) if (item.id == id) return item;
        for (ChatDetails.Section section : details.sections)
            for (ChatDetails.Item item : section.rows) if (item.id == id) return item;
        return null;
    }

    private static void twoVersionsSayWhomTheyAffect() {
        ChatDetails open = of(direct());
        check(row(open, ChatDetails.Id.THEME).action == ChatDetails.Action.THEME
                && row(open, ChatDetails.Id.THEME).choices.isEmpty(), "one sheet holds the themes");
        check(labels(row(open, ChatDetails.Id.QUICK_REACTION).choices).equals(Arrays.asList(
                "Quick reaction on this device only", "Quick reaction for everyone in the chat")), "emoji choices");
        check(THUMB.equals(row(open, ChatDetails.Id.QUICK_REACTION).note),
                "the current emoji is shown");
        check(labels(row(open, ChatDetails.Id.MUTE).choices).equals(Arrays.asList(
                "Mute messages on this device only", "Mute on your account (all devices)")), "mute choices");
        check(row(of(chat("1", "15", "1", "1", "0", "8", "0", "0")), ChatDetails.Id.QUICK_REACTION).choices.size() == 2,
                "an encrypted chat has both versions");
        ChatDetails held = of(chat("1", "15", "1", "1", "1", "8", "0", "0"));
        check(row(held, ChatDetails.Id.QUICK_REACTION).action == ChatDetails.Action.DEVICE_EMOJI
                && row(held, ChatDetails.Id.MUTE).action == ChatDetails.Action.DEVICE_MUTE,
                "a waiting encrypted chat has only this device's versions");
    }

    private static void muteSaysWhereItIsOn() {
        ChatDetails.Local own = new ChatDetails.Local(false, true, false, false);
        own.itself = true;
        ChatDetails alone = ChatDetails.of(direct(), false, THUMB, NOW, own);
        check(row(alone, ChatDetails.Id.AUDIO_CALL) == null && row(alone, ChatDetails.Id.VIDEO_CALL) == null
                && row(alone, ChatDetails.Id.MESSENGER) == null && row(alone, ChatDetails.Id.SEARCH) != null
                && row(of(direct()), ChatDetails.Id.AUDIO_CALL) != null, "nobody to call in the chat with yourself");
        ChatDetails.Item mute = row(of(direct()), ChatDetails.Id.MUTE);
        check("Mute".equals(mute.label) && of(direct()).muted.isEmpty(), "not muted");

        ChatDetails here = ChatDetails.of(direct(), true, THUMB, NOW);
        check("Unmute".equals(row(here, ChatDetails.Id.MUTE).label)
                && "Muted on this device".equals(here.muted)
                && "Unmute messages on this device only".equals(row(here, ChatDetails.Id.MUTE).choices.get(0).label),
                "muted on this device");

        for (String until : new String[] {"-1", "2000000"}) {
            ChatDetails account = ChatDetails.of(chat("0", "1", "1", "1", "0", "8", "0", until), false, THUMB, NOW);
            check("Unmute".equals(row(account, ChatDetails.Id.MUTE).label)
                    && "Muted on your account (all devices)".equals(account.muted)
                    && "Muted on your account (all devices) · change"
                            .equals(row(account, ChatDetails.Id.MUTE).choices.get(1).label), "muted on the account");
        }
        ChatManageFlow.Chat lapsed = chat("0", "1", "1", "1", "0", "8", "0", "999");
        check(of(lapsed).muted.isEmpty() && "Mute".equals(row(of(lapsed), ChatDetails.Id.MUTE).label), "lapsed");
        ChatDetails both = ChatDetails.of(chat("0", "1", "1", "1", "0", "8", "0", "-1"), true, THUMB, NOW);
        check("Muted on this device and on your account".equals(both.muted), "both");
        // A request cannot be muted on the account, so the button speaks for this device alone.
        ChatDetails held = ChatDetails.of(chat("0", "1", "1", "1", "1", "8", "0", "-1"), false, THUMB, NOW);
        check("Mute".equals(row(held, ChatDetails.Id.MUTE).label), "no unmute it cannot do");
        check("Unmute".equals(ChatDetails.menu(direct(), true, false, NOW).get(0).label), "the menu agrees");
    }

    private static void theLineUnderTheName() {
        check("Not end-to-end encrypted".equals(of(direct()).line), "one to one");
        check("2 members · Not end-to-end encrypted".equals(of(group()).line), "group");
        check("Not end-to-end encrypted".equals(of(chat("0", "2", "1", "0", "0", "", "0", "0")).line),
                "no saved member list, no count");
        check("End-to-end encrypted".equals(of(chat("1", "16", "1", "1", "0", "", "0", "0")).line), "encrypted");
        check(of(null).line.isEmpty() && of(chat("0", "3", "1", "1", "0", "", "0", "0")).line.isEmpty(), "unknown");
    }

    private static ChatDetails.Item receipts(ChatManageFlow.Chat chat, Boolean off, boolean sending,
            boolean sharing) {
        ChatDetails details = ChatDetails.of(chat, false, THUMB, NOW, new ChatDetails.Local(off, sending, sharing, false));
        for (ChatDetails.Section section : details.sections)
            for (ChatDetails.Item item : section.rows)
                if (item.id == ChatDetails.Id.READ_RECEIPTS) return item;
        return null;
    }

    private static void stands(ChatDetails.Item item, boolean checked, boolean enabled, String label) {
        check(item != null && item.checked == checked && item.enabled == enabled
                && item.action == ChatDetails.Action.DEVICE_RECEIPTS
                && item.note.equals(enabled ? ChatDetails.THIS_DEVICE : ChatDetails.OFF_IN_SETTINGS), label);
    }

    private static ChatDetails.Item mentions(ChatManageFlow.Chat chat, boolean on) {
        ChatDetails details = ChatDetails.of(chat, false, THUMB, NOW, new ChatDetails.Local(null, false, false, on));
        for (ChatDetails.Section section : details.sections)
            for (ChatDetails.Item item : section.rows)
                if (item.id == ChatDetails.Id.MENTIONS) return item;
        return null;
    }

    private static void mentionRows() {
        for (ChatManageFlow.Chat group : new ChatManageFlow.Chat[] {group(),
                chat("1", "16", "1", "1", "0", "", "0", "0")}) {
            ChatDetails.Item off = mentions(group, false);
            check(off != null && !off.checked && off.enabled && off.action == ChatDetails.Action.DEVICE_MENTIONS
                    && off.note.equals(ChatDetails.MENTIONS_NOTE), "off until chosen, and no account switch holds it");
            check(mentions(group, true).checked, "on once chosen");
        }
        check(mentions(direct(), false) == null && mentions(chat("1", "15", "1", "1", "0", "8", "0", "0"), false) == null,
                "every message of a one-to-one is for the person");
        check(mentions(chat("0", "2", "0", "1", "0", "", "0", "0"), false) == null, "a left group");
        check(mentions(chat("0", "2", "1", "1", "2", "", "0", "0"), false) == null, "a held group never notifies");
        check(mentions(null, false) == null, "an unreadable chat");
    }

    private static void readReceipts() {
        ChatManageFlow.Chat sealed = chat("1", "15", "1", "1", "0", "8", "0", "0");
        stands(receipts(direct(), false, true, false), true, true, "a plain chat needs only Allow sending");
        stands(receipts(group(), true, true, true), false, true, "turned off for a group");
        stands(receipts(direct(), false, false, true), false, false, "the account switch wins");
        stands(receipts(direct(), true, false, false), false, false, "off both ways");
        stands(receipts(sealed, false, true, true), true, true, "encrypted with both on");
        stands(receipts(sealed, false, true, false), false, false, "encrypted needs sharing too");
        stands(receipts(sealed, false, false, true), false, false, "encrypted needs sending too");
        stands(receipts(chat("1", "16", "1", "1", "0", "", "0", "0"), false, true, true), true, true,
                "an encrypted group");
        check(receipts(direct(), null, true, true) == null, "nothing is shown when the choice cannot be read");
        check(receipts(null, false, true, true) == null, "nor when the chat cannot");
        check(receipts(chat("0", "1", "1", "1", "1", "8", "0", "0"), false, true, true) == null,
                "a request is never told anyway");
        check(receipts(chat("0", "1", "1", "1", "0", "8", "1", "0"), false, true, true) == null,
                "nor is a blocked person");
        check(receipts(chat("0", "2", "0", "1", "0", "", "0", "0"), false, true, true) == null, "a left group");
        check(receipts(chat("0", "3", "1", "1", "0", "", "0", "0"), false, true, true) == null, "an unknown kind");
        check(of(direct()).sections.get(2).rows.get(0).id != ChatDetails.Id.READ_RECEIPTS
                && of(direct()).sections.get(2).rows.get(0).checked == null, "no row without the saved choices");
    }

    /** A restricted one-to-one: the way back, no receipts, and a mark that stays here. */
    private static void restrictedChats() {
        for (String[] kind : new String[][] {{"0", "1"}, {"1", "15"}}) {
            ChatManageFlow.Chat chat = ChatManageFlow.Chat.parse(new String[] {kind[0], kind[1], "1", "1",
                    "Synthetic", "0", "0", "8", "0", "0", "", "", "0", "13 14 16 19 20", "1", "7", "", "", "0",
                    "8", "Sam Sample", "", "0"});
            List<String> support = labels(of(chat).sections.get(2).rows);
            check(!menu(chat, false).contains("Pin") && !rows(chat, true).contains("Unpin"), "in no main list to pin in");
            check(support.contains("Unrestrict") && !support.contains("Restrict")
                    && support.indexOf("Unrestrict") + 1 == support.indexOf("Block"), "details " + support);
            ChatDetails.Item off = receipts(chat, false, true, true);
            check(off != null && !off.checked && !off.enabled && ChatDetails.OFF_RESTRICTED.equals(off.note),
                    "no receipts while restricted, and it says why");
            List<ChatDetails.Item> menu = ChatDetails.menu(chat, false, false, NOW, true);
            check(labels(menu).contains("Unrestrict")
                    && ChatDetails.MARK_UNREAD.equals(menu.get(1).label), "menu " + labels(menu));
        }
        List<ChatDetails.Item> menu = ChatDetails.menu(direct(), false, false, NOW, true);
        check(labels(menu).indexOf("Restrict") + 1 == labels(menu).indexOf("Block"), "beside block " + labels(menu));
        for (ChatDetails.Item item : menu) if ("Restrict".equals(item.label))
            check(item.id == ChatDetails.Id.RESTRICT && item.option == ChatManageFlow.Option.RESTRICT
                    && item.action == ChatDetails.Action.MANAGE && !item.danger, "the row");
    }

    private static List<String> menu(ChatManageFlow.Chat chat, Boolean pinned) {
        return labels(ChatDetails.menu(chat, false, false, NOW, false, pinned));
    }

    private static List<String> rows(ChatManageFlow.Chat chat, Boolean pinned) {
        List<String> found = new ArrayList<>();
        ChatDetails.Local local = new ChatDetails.Local(null, true, true, false, pinned);
        for (ChatDetails.Section section : ChatDetails.of(chat, false, THUMB, NOW, local).sections)
            found.addAll(labels(section.rows));
        return found;
    }

    /** Pin or Unpin, in the list menu and the details, for the chats of the main list alone. */
    private static void pinning() {
        // Plain and encrypted, one-to-one and group.
        for (ChatManageFlow.Chat chat : new ChatManageFlow.Chat[] {direct(), group(),
                chat("1", "15", "1", "1", "0", "8", "0", "0"), chat("1", "16", "1", "1", "0", "", "0", "0")}) {
            check(menu(chat, false).contains("Pin") && !menu(chat, false).contains("Unpin"), "offers to pin");
            check(menu(chat, true).contains("Unpin") && !menu(chat, true).contains("Pin"), "offers to unpin");
            check(rows(chat, false).contains("Pin") && !rows(chat, false).contains("Unpin"), "details pin");
            check(rows(chat, true).contains("Unpin") && !rows(chat, true).contains("Pin"), "details unpin");
            for (ChatDetails.Item item : ChatDetails.menu(chat, false, false, NOW, false, false))
                if ("Pin".equals(item.label)) check(item.action == ChatDetails.Action.PIN_CHAT && !item.danger, "pins");
            for (ChatDetails.Item item : ChatDetails.menu(chat, false, false, NOW, false, true))
                if ("Unpin".equals(item.label)) check(item.action == ChatDetails.Action.UNPIN_CHAT, "unpins");
        }
        // Not where the pin is unreadable, nor in a request, spam, archived, hidden or unreadable chat.
        List<String> unread = menu(direct(), null);
        check(!unread.contains("Pin") && !unread.contains("Unpin") && !rows(direct(), null).contains("Pin"),
                "an unreadable pin offers neither");
        for (String folder : new String[] {"1", "2", "3", "4"}) {
            ChatManageFlow.Chat away = chat("0", "1", "1", "1", folder, "8", "0", "0");
            for (Boolean pinned : new Boolean[] {false, true}) {
                check(!menu(away, pinned).contains("Pin") && !menu(away, pinned).contains("Unpin"), "menu " + folder);
                check(!rows(away, pinned).contains("Pin") && !rows(away, pinned).contains("Unpin"), "rows " + folder);
            }
        }
        check(!menu(null, false).contains("Pin"), "an unknown chat");
    }

    /** The menu of a held chat: the same choices in Messenger's order, with a group and a bubble where they fit. */
    private static void heldMenu() {
        List<String> plain = labels(ChatDetails.held(direct(), false, true, NOW, true, false, true));
        check(plain.equals(Arrays.asList("Pin", "Archive", "Mute", "Create group chat with " + direct().shownName(),
                ChatDetails.BUBBLE, "Mark as read", "Chat info", "Restrict", "Block", "Delete chat")), "the order " + plain);
        check(!labels(ChatDetails.held(direct(), false, true, NOW, true, false, false)).contains(ChatDetails.BUBBLE),
                "no bubble where they are off");
        for (ChatManageFlow.Chat chat : new ChatManageFlow.Chat[] {null, direct(), group(),
                chat("0", "1", "1", "1", "1", "8", "0", "0"), chat("0", "1", "1", "1", "0", "8", "1", "0")}) {
            List<ChatDetails.Item> menu = ChatDetails.menu(chat, false, false, NOW, true, false);
            List<ChatDetails.Item> held = ChatDetails.held(chat, false, false, NOW, true, false, true);
            check(labels(held).containsAll(labels(menu)), "nothing of the menu is lost");
            int more = 0;
            for (ChatDetails.Item item : held)
                if (item.id == ChatDetails.Id.GROUP || item.id == ChatDetails.Id.BUBBLE) more++;
            check(held.size() == menu.size() + more, "nothing twice");
            if (chat == null || chat.held() || chat.blocked) check(more == 0, "neither for a chat that is not written to");
        }
        check(!labels(ChatDetails.held(group(), false, false, NOW, true, false, true)).toString().contains("Create group"),
                "a group makes no other");
    }

    private static ChatDetails.Item timerRow(ChatManageFlow.Chat chat, Long setting) {
        ChatDetails details = ChatDetails.of(chat, false, THUMB, NOW,
                new ChatDetails.Local(null, false, false, false, null, setting));
        ChatDetails.Item found = null;
        for (ChatDetails.Section section : details.sections)
            for (ChatDetails.Item item : section.rows)
                if (item.id == ChatDetails.Id.DISAPPEARING) {
                    check(found == null && ChatDetails.SUPPORT.equals(section.heading), "one row, under support");
                    found = item;
                }
        return found;
    }

    private static void disappearingMessages() {
        long off = -1, day = 86_400L << 1, week = 7 * 86_400L << 1, seen = 300L << 1 | 1;
        // With one other person, and the chat with yourself, which names no one else.
        for (String peer : new String[] {"8", ""}) {
            ChatManageFlow.Chat sealed = chat("1", "15", "1", "1", "0", peer, "0", "0");
            ChatDetails.Item row = timerRow(sealed, off);
            check(row != null && "Disappearing messages".equals(row.label) && "Off".equals(row.note)
                    && row.action == ChatDetails.Action.DISAPPEARING && row.checked == null && !row.danger, "off");
            check("24 hours".equals(timerRow(sealed, day).note), "a day");
            check("7 days".equals(timerRow(sealed, week).note), "a week");
            check("After being seen".equals(timerRow(sealed, seen).note), "seen once");
            check(timerRow(sealed, null) == null, "no row while the setting cannot be asked for");
            for (ChatDetails.Item item : ChatDetails.menu(sealed, false, false, NOW, true, false))
                check(item.action != ChatDetails.Action.DISAPPEARING, "not in the short menu");
        }
        check(timerRow(chat("1", "15", "1", "1", "3", "8", "0", "0"), day) != null, "an archived chat");
        // Never a group, a plain chat, a request, spam or hidden chat, a blocked person or an unread one.
        for (ChatManageFlow.Chat chat : new ChatManageFlow.Chat[] {direct(), group(),
                chat("1", "16", "1", "1", "0", "", "0", "0"), chat("1", "15", "1", "1", "1", "8", "0", "0"),
                chat("1", "15", "1", "1", "2", "8", "0", "0"), chat("1", "15", "1", "1", "4", "8", "0", "0"),
                chat("1", "15", "1", "1", "0", "8", "1", "0"), null})
            check(timerRow(chat, day) == null && timerRow(chat, off) == null, "no row");
        check(Arrays.equals(ChatDetails.timers(off), new long[] {off, day}), "off and a day");
        check(Arrays.equals(ChatDetails.timers(day), new long[] {off, day}), "a day is already offered");
        check(Arrays.equals(ChatDetails.timers(week), new long[] {off, day, week}), "and the present one");
        check(Arrays.equals(ChatDetails.timers(seen), new long[] {off, day, seen}), "and seen once");
    }

    public static void main(String[] args) {
        disappearingMessages();
        restrictedChats();
        eachKindInOrder();
        readReceipts();
        mentionRows();
        everyChatKeepsItsOptions();
        factsAreShownOnlyWhereTheyHold();
        resetLinkIsForAnAdmin();
        twoVersionsSayWhomTheyAffect();
        muteSaysWhereItIsOn();
        theLineUnderTheName();
        pinning();
        heldMenu();
        System.out.println("ChatDetailsTest: " + checks + " checks passed");
    }
}
