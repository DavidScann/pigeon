package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.function.Consumer;
import java.util.function.LongConsumer;

/**
 * Which chat management choices apply, what each one asks first, and one command at a time from the
 * question to its outcome. No Android types, so a host test can drive it. All calls, including every
 * callback, happen on one thread.
 *
 * <p>The server requests behind these commands are unverified against a live account.
 */
final class ChatManageFlow {
    /** Matches the numbers in {@code web_connector/manage.rs}. */
    static final int RENAME = 1, ADD = 2, REMOVE = 3, LEAVE = 4, DELETE = 5, MUTE = 6, CREATE = 7,
            ACCEPT = 8, BLOCK = 9, UNBLOCK = 10;
    /**
     * These two actions use the message APIs, never the native chat-management command numbers. The
     * second is "Remove for you" in an encrypted chat.
     */
    static final int REMOVE_MESSAGE = 11, REMOVE_LOCAL = 12;
    /** Also a number in {@code web_connector/manage.rs}. */
    static final int NICKNAME = 13, QUICK_EMOJI = 14, THEME = 16;
    /** A group photo is queued by its own native call, with its bytes. */
    static final int PHOTO = 15;
    /** Also numbers in {@code web_connector/manage.rs}; the command's name is the message ID. */
    static final int PIN = 17, UNPIN = 18;
    /**
     * Also numbers in {@code web_connector/manage.rs}. Archiving has its own number all the way down:
     * on the wire it is the delete task with one value changed, and nothing here may stand for both.
     */
    static final int ARCHIVE = 19, UNARCHIVE = 20, MARK_UNREAD = 21, MAKE_ADMIN = 22, REMOVE_ADMIN = 23;
    /** Also numbers in {@code web_connector/manage.rs}. */
    static final int APPROVAL_ON = 24, APPROVAL_OFF = 25;
    /** Also numbers in {@code web_connector/manage.rs}: a person's card, and an unblock that names no chat. */
    static final int SHARE_CONTACT = 26, UNBLOCK_PERSON = 27;
    /** Also numbers in {@code web_connector/manage.rs}; the last names no chat. */
    static final int RESTRICT = 28, UNRESTRICT = 29, UNRESTRICT_PERSON = 30;
    /** Also a number in {@code web_connector/manage.rs}: replaces the group's invite link. */
    static final int RESET_INVITE = 31;
    /** An encrypted chat's disappearing setting; it has its own native call, like a message's removal. */
    static final int DISAPPEARING = 32;
    /** "Delete chat" for an encrypted chat, on our own devices. Its own native call too. */
    static final int DELETE_SEALED = 33;
    /** The name of a command of the two above whose question said our other devices are told. */
    private static final String TELL = "tell";
    static final String REMOVED_UNTOLD = "Removed from this device. Your other devices weren\u2019t told.";
    static final String REMOVED_UNKNOWN = "Removed from this device. Your other devices may not have been told.";
    static final String DELETED_UNTOLD = "Deleted from this device. Your other devices weren\u2019t told.";
    static final String DELETED_UNKNOWN = "Deleted from this device. Your other devices may not have been told.";
    static final String CONTACT_SENT = "Contact sent";
    static final String INVITE_RESET = "Invite link reset. The new link shows here once Messenger sends it.";
    static final int MAX_NICKNAME = 50;
    static final long POLL_MS = 300, TIMEOUT_MS = 60_000, SAVED_TIMEOUT_MS = 15_000;
    /** Longer than the upload and the task together, so a late task is never reported early. */
    static final long PHOTO_TIMEOUT_MS = 120_000;
    static final long MUTE_UNTIL_OFF = -1, MUTE_OFF = 0;
    static final int MAX_NAME = 100;

    static final String SENDING_OFF = "Nothing was sent. Turn on Allow sending in Settings first.";
    static final String OFFLINE = "Nothing was sent. You are offline.";
    static final String REFUSED = "Nothing was sent. This change cannot be made right now.";
    static final String BUSY = "Still waiting for the last change.";
    static final String SENDING = "Sending to Messenger…";
    static final String DONE = "Done.";
    static final String PARTIAL_TITLE = "Couldn't add everyone to group";
    static final String PARTIAL = "Some of these people were not added. Check who is in the group.";
    static final String FAILED = "Failed. The change was not made.";
    static final String UNKNOWN = "Unknown: Messenger has not confirmed this change. It may or may not have "
            + "happened. It will not be sent again; check the chat before trying again.";
    static final String ARCHIVE_UNKNOWN = "Messenger has not shown this chat as archived, so it cannot be told "
            + "whether it was. It will not be sent again. Look in Chats and in Archived chats, and in Meta’s "
            + "Messenger, before trying again.";
    static final String UNARCHIVE_UNKNOWN = "Messenger has not shown this chat back in Chats, so it cannot be told "
            + "whether it is. It will not be sent again. Look in Chats and in Archived chats before trying again.";
    static final String GONE_TITLE = "Check this chat";
    static final String GONE = "Messenger said this chat was removed, not moved. It cannot be told whether it "
            + "was deleted on your account. Look for it in Meta’s Messenger. Nothing more is sent.";
    static final String ARCHIVED = "Chat archived", UNARCHIVED = "Chat unarchived", UNREAD_DONE = "Marked as unread";
    static final String UNREAD_RESTRICTED = "Marked unread on this device only. Nothing is sent for a restricted "
            + "person\u2019s chat.";
    static final String UNREAD_SENDING_OFF = "Marked unread on this device only. Turn on Allow sending to mark it "
            + "on your account.";
    static final String UNREAD_OFFLINE = "Marked unread on this device only. You are offline.";
    static final String UNREAD_REFUSED = "Marked unread on this device only. Messenger did not accept the change "
            + "on your account.";
    static final String UNREAD_UNKNOWN = "Marked unread on this device. Messenger has not confirmed it on your "
            + "account.";
    /** Messenger\u2019s own words for a restriction and its end. */
    static final String RESTRICTED_DONE = "%s is restricted.", UNRESTRICTED_DONE = "%s is unrestricted.";
    static final String RESTRICTED_LINE = "You restricted %s";
    /** A restriction without a clear answer is treated as made for receipts and typing. */
    static final String RESTRICT_UNKNOWN = "Messenger has not confirmed this. It may or may not have happened, and "
            + "it will not be sent again. Until it is known, this app sends this person no read receipt or typing "
            + "signal.";
    static final String LIST_STALE = "This member list was out of date. Nothing was sent. Check it and try again.";
    static final String SETTING_STALE = "This setting was out of date. Nothing was sent. Check it and try again.";

    /**
     * {@code PARTIAL} is an add that only some of the people were part of. {@code GONE} is an archive
     * or unarchive after which Messenger said the chat was removed.
     */
    enum Outcome { DONE, PARTIAL, FAILED, UNKNOWN, GONE }

    static final class Member {
        /** The saved name and what this chat calls the person; either can be empty. */
        final String id, name, nickname;
        /** Messenger's rows name them an admin of the group. */
        final boolean admin;

        Member(String id, String name, String nickname) {
            this(id, name, nickname, false);
        }

        Member(String id, String name, String nickname, boolean admin) {
            this.id = id;
            this.name = name;
            this.nickname = nickname;
            this.admin = admin;
        }

        /** The nickname when there is one, else the name. */
        String shown() { return nickname.isEmpty() ? name : nickname; }
    }

    /** One saved chat, as {@code NativeChatManager.infoNative} lays it out: fifteen values, then four a member. */
    static final class Chat {
        final boolean encrypted, member, listed, blocked;
        /** The account is an admin of this group. */
        final boolean admin;
        final int kind;
        /** The folder the chat is in: inbox 0, requests 1, spam 2, archived 3, hidden 4. */
        final String folder;
        /** The other person of a one-to-one chat, or empty. */
        final String peer;
        final String name;
        final long muteUntil;
        /** The group's invite link while it is on, or empty. It lets anyone join: never logged. */
        final String invite;
        /** Whether an admin must approve new members, or null when Messenger never said. */
        final Boolean approval;
        /** A disappearing timer is set. Nothing is deleted because of it. */
        final boolean disappearing;
        final List<Member> members;
        /**
         * The numbers of the settings an encrypted chat offers, as the native side says: its one list
         * ({@code SEALED_SETTINGS} in {@code web_connector/manage.rs}) decides.
         */
        private final String sealed;
        /** The account restricted the other person of this one-to-one, and has not also blocked them. */
        final boolean restricted;

        private Chat(String[] v, int kind, long muteUntil, List<Member> members) {
            this.encrypted = !"0".equals(v[0]);
            this.kind = kind;
            this.member = "1".equals(v[2]);
            this.listed = "1".equals(v[3]);
            this.name = v[4];
            this.folder = v[6];
            this.peer = v[7];
            this.blocked = "1".equals(v[8]);
            this.admin = "1".equals(v[9]);
            this.invite = v[10];
            this.approval = "1".equals(v[11]) ? Boolean.TRUE : "0".equals(v[11]) ? Boolean.FALSE : null;
            this.disappearing = "1".equals(v[12]);
            this.sealed = " " + v[13] + " ";
            this.restricted = "1".equals(v[14]);
            this.muteUntil = muteUntil;
            this.members = members;
        }

        static Chat parse(String[] v) {
            if (v == null || v.length < 15 || (v.length - 15) % 4 != 0) return null;
            try {
                List<Member> members = new ArrayList<>();
                for (int i = 15; i < v.length; i += 4)
                    members.add(new Member(v[i], v[i + 1], v[i + 2], "1".equals(v[i + 3])));
                return new Chat(v, Integer.parseInt(v[1]), Long.parseLong(v[5]),
                        Collections.unmodifiableList(members));
            } catch (NumberFormatException malformed) {
                return null;
            }
        }

        /** A one-to-one (1) or group (2) without encryption. */
        boolean plain() { return !encrypted && (kind == 1 || kind == 2); }

        /** A plain group the account is in. */
        boolean inGroup() { return plain() && kind == 2 && member; }

        /** A plain group the account is in and runs. */
        boolean runsGroup() { return inGroup() && admin; }

        /** An encrypted group the account is in: only its name, photo and members can change. */
        boolean sealedGroup() { return encrypted && kind == 16 && member; }

        /** Whether an encrypted chat offers the setting with this number. */
        boolean offers(int action) { return encrypted && sealed.contains(" " + action + " "); }

        boolean mutedAt(long now) { return muteUntil == MUTE_UNTIL_OFF || muteUntil > now; }

        /** Waiting in Message requests or Spam. */
        boolean request() { return "1".equals(folder) || "2".equals(folder); }

        /** Outside Chats and Archived, where it cannot be replied to. */
        boolean held() { return request() || "4".equals(folder); }

        /** A one-to-one or group, with or without encryption. */
        boolean known() { return plain() || encrypted && (kind == 15 || kind == 16); }

        /** An encrypted chat this device can name to another: a group, or one whose people are saved. */
        boolean sealedDeletable() { return encrypted && (kind == 16 || kind == 15 && listed); }

        /** The chat's name or the other person's, or empty. A nickname comes first. */
        String shownName() {
            for (Member one : members) if (one.id.equals(peer) && !one.shown().isEmpty()) return one.shown();
            return name;
        }

        /** The member with this ID, or one with no names saved. */
        Member member(String id) {
            for (Member one : members) if (one.id.equals(id)) return one;
            return new Member(id, "", "");
        }

        /** The other person's name, or a plain stand-in while none is saved. */
        String who() {
            String shown = shownName();
            return shown.isEmpty() ? "this person" : shown;
        }
    }

    enum Option {
        MEMBERS, RENAME, PHOTO, NICKNAMES, QUICK_EMOJI, THEME, MUTE, ARCHIVE, UNARCHIVE, LEAVE, DELETE, ACCEPT, BLOCK,
        UNBLOCK, APPROVAL, RESTRICT, UNRESTRICT, RESET_INVITE
    }

    /** What to offer in place of the composer. A blocked person's chat elsewhere needs only the way back. */
    static List<Option> heldOptions(Chat chat) {
        if (chat != null && chat.held()) return options(chat);
        return chat != null && chat.known() && chat.blocked && !chat.peer.isEmpty()
                ? Collections.singletonList(Option.UNBLOCK) : Collections.<Option>emptyList();
    }

    /** The line a restricted person\u2019s chat carries above the composer, or null for any other chat. */
    static String restrictedLine(Chat chat) {
        return chat != null && chat.known() && chat.restricted && !chat.held()
                ? String.format(RESTRICTED_LINE, chat.who()) : null;
    }

    /**
     * Restrict or unrestrict, beside block, for the other person of a one-to-one. Where they are
     * blocked as well the block is what shows. Nobody is newly restricted from a held chat.
     */
    private static Option restriction(Chat chat) {
        if (chat.peer.isEmpty() || chat.blocked || chat.kind != 1 && chat.kind != 15) return null;
        if (chat.restricted) return Option.UNRESTRICT;
        return chat.held() ? null : Option.RESTRICT;
    }

    static List<Option> options(Chat chat) {
        List<Option> out = new ArrayList<>();
        if (chat == null || !chat.known()) return out;
        Option block = chat.peer.isEmpty() ? null : chat.blocked ? Option.UNBLOCK : Option.BLOCK;
        if (chat.held()) {
            if (chat.request()) out.add(Option.ACCEPT);
            if (chat.plain() || chat.sealedDeletable()) out.add(Option.DELETE);
            if (restriction(chat) != null) out.add(restriction(chat));
            if (block != null) out.add(block);
            return out;
        }
        if (!chat.plain()) {
            sealedOptions(chat, block, out);
            return out;
        }
        if (chat.inGroup()) {
            out.add(Option.MEMBERS);
            out.add(Option.RENAME);
            out.add(Option.PHOTO);
            // Offered as a change of admin is, and only when the setting is known.
            if (chat.admin && chat.approval != null) out.add(Option.APPROVAL);
            // Only an admin, and only a link the saved rows show: nothing here makes a first one.
            if (chat.runsGroup() && !chat.invite.isEmpty()) out.add(Option.RESET_INVITE);
        }
        // A group sets nicknames from its member list.
        if (chat.kind == 1 && !chat.peer.isEmpty() && (chat.member || !chat.listed)) out.add(Option.NICKNAMES);
        // A one-to-one may be saved without its member list.
        boolean inside = chat.member || chat.kind == 1 && !chat.listed;
        // Changes everyone sees are not offered toward a blocked person.
        if (inside && !chat.blocked) {
            out.add(Option.QUICK_EMOJI);
            out.add(Option.THEME);
        }
        if (inside) out.add(Option.MUTE);
        // By the folder alone, as for deleting: a group that was left can be put away too.
        if ("0".equals(chat.folder)) out.add(Option.ARCHIVE);
        else if ("3".equals(chat.folder)) out.add(Option.UNARCHIVE);
        if (chat.inGroup()) out.add(Option.LEAVE);
        if (restriction(chat) != null) out.add(restriction(chat));
        if (block != null) out.add(block);
        out.add(Option.DELETE);
        return out;
    }

    /** An encrypted chat: a group's name, photo and members, the settings it offers, and delete. */
    private static void sealedOptions(Chat chat, Option block, List<Option> out) {
        if (chat.sealedGroup()) {
            out.add(Option.MEMBERS);
            out.add(Option.RENAME);
            out.add(Option.PHOTO);
        }
        // A group sets nicknames from its member list.
        boolean inside = chat.member || chat.kind == 15 && !chat.listed;
        if (chat.kind == 15 && inside && !chat.peer.isEmpty() && chat.offers(NICKNAME)) out.add(Option.NICKNAMES);
        if (inside && !chat.blocked) {
            if (chat.offers(QUICK_EMOJI)) out.add(Option.QUICK_EMOJI);
            if (chat.offers(THEME)) out.add(Option.THEME);
        }
        if ("0".equals(chat.folder) && chat.offers(ARCHIVE)) out.add(Option.ARCHIVE);
        else if ("3".equals(chat.folder) && chat.offers(UNARCHIVE)) out.add(Option.UNARCHIVE);
        if (chat.sealedGroup()) out.add(Option.LEAVE);
        if (restriction(chat) != null) out.add(restriction(chat));
        if (block != null) out.add(block);
        if (chat.sealedDeletable()) out.add(Option.DELETE);
    }

    /** What to send, and the question asked first. A null title sends without asking. */
    static final class Command {
        final int action;
        final String thread, name, title, message, button;
        final String[] ids;
        final long muteUntil;
        /** A group photo's JPEG, or null. */
        final byte[] photo;
        /** Who a restriction or its end is about, for the line that says it was done; else empty. */
        final String who;

        private Command(int action, String thread, String name, String[] ids, long muteUntil, byte[] photo,
                String title, String message, String button, String who) {
            this.who = who;
            this.photo = photo;
            this.action = action;
            this.thread = thread;
            this.name = name;
            this.ids = ids;
            this.muteUntil = muteUntil;
            this.title = title;
            this.message = message;
            this.button = button;
        }

        private static Command of(int action, String thread, String name, String[] ids, long muteUntil) {
            return new Command(action, thread, name, ids, muteUntil, null, null, null, null, "");
        }

        private Command asking(String title, String message, String button) {
            return new Command(action, thread, name, ids, muteUntil, photo, title, message, button, who);
        }

        private Command about(String who) {
            return new Command(action, thread, name, ids, muteUntil, photo, title, message, button, who);
        }

        /**
         * The command of an option that needs nothing typed or picked, or null for every other option.
         * Delete is made for {@link Option#DELETE} and for nothing else; there is no fallback. An
         * encrypted chat's delete is {@link #deleteSealed}, which needs more than the chat.
         */
        static Command chosen(Option option, String thread, Chat chat) {
            switch (option) {
                case ARCHIVE: return archive(thread);
                case UNARCHIVE: return unarchive(thread);
                case LEAVE: return leave(thread);
                case ACCEPT: return accept(thread);
                case BLOCK: return block(thread, chat.who());
                case UNBLOCK: return unblock(thread);
                case RESTRICT: return restrict(thread, chat.who());
                case UNRESTRICT: return unrestrict(thread, chat.who());
                case DELETE: return chat.encrypted ? null : delete(thread, chat.inGroup(), !chat.held());
                default: return null;
            }
        }

        static Command archive(String thread) {
            return of(ARCHIVE, thread, "", new String[0], 0).asking("Archive this chat?",
                    "It moves out of Chats to Archived chats on your account, on all your devices. Archiving does "
                            + "not delete it. You find it in Settings under Archived chats.", "Archive");
        }

        static Command unarchive(String thread) {
            return of(UNARCHIVE, thread, "", new String[0], 0);
        }

        static Command markUnread(String thread) {
            return of(MARK_UNREAD, thread, "", new String[0], 0);
        }

        /** {@code who} names the person in the question. */
        static Command admin(String thread, String id, String who, boolean make) {
            return of(make ? MAKE_ADMIN : REMOVE_ADMIN, thread, "", new String[]{ id }, 0).asking(
                    make ? "Make " + who + " an admin?" : "Remove " + who + " as admin?",
                    make ? who + " will be able to remove people from this group and choose its admins, including "
                            + "removing you as admin. Everyone in the group can see this change."
                            : who + " stays in the group but can no longer manage it as an admin. Everyone in the "
                                    + "group can see this change.",
                    make ? "Make admin" : "Remove admin");
        }

        /** Turns the approval of new members on or off for the group. */
        static Command approval(String thread, boolean on) {
            return of(on ? APPROVAL_ON : APPROVAL_OFF, thread, "", new String[0], 0).asking(
                    on ? "Require approval to join?" : "Stop requiring approval?",
                    on ? "New people need to be approved by group admins before they join. Everyone in the group "
                            + "can see this change. Requests to join are not listed in this app."
                            : "New people can join this group without an admin approving them. Everyone in the "
                                    + "group can see this change.",
                    on ? "Require approval" : "Turn off");
        }

        /** Replaces the group's invite link. The new one is not asked for here: Messenger sends it back. */
        static Command resetInvite(String thread) {
            return of(RESET_INVITE, thread, "", new String[0], 0).asking("Reset invite link?",
                    "The current link will stop working. People who already joined stay in the group.", "Reset");
        }

        static Command quickEmoji(String thread, String emoji) {
            return of(QUICK_EMOJI, thread, emoji, new String[0], 0).asking("Change it for everyone?",
                    "Everyone in this chat will see " + emoji + " as its quick emoji. Once Messenger confirms it, "
                            + "your own choice for this chat on this device is removed.", "Change");
        }

        static Command theme(String thread, String theme) {
            return of(THEME, thread, "", new String[]{ theme }, 0).asking("Change the theme for everyone?",
                    "Everyone in this chat will see the new theme. A chat color set on this device still shows "
                            + "here.", "Change");
        }

        static Command photo(String thread, byte[] jpeg) {
            return new Command(PHOTO, thread, "", new String[0], 0, jpeg, "Change the group photo?",
                    "Everyone in this group will see this picture. It is uploaded without end-to-end encryption.",
                    "Change photo", "");
        }

        static Command pin(String thread, String id, boolean pin) {
            return of(pin ? PIN : UNPIN, thread, id, new String[0], 0).asking(
                    pin ? "Pin message?" : "Unpin message?",
                    "Everyone in the chat can see pinned messages. You can see and unpin messages from the chat "
                            + "details.", pin ? "Pin" : "Unpin");
        }

        static Command rename(String thread, String name) {
            return of(RENAME, thread, name, new String[0], 0).asking("Rename group?",
                    "Everyone in the group will see the new name “" + name + "”.", "Rename");
        }

        /** An empty {@code name} clears the nickname. {@code who} names the person in the question. */
        static Command nickname(String thread, String id, String name, String who) {
            boolean clear = name.isEmpty();
            return of(NICKNAME, thread, name, new String[]{ id }, 0).asking(
                    clear ? "Clear nickname?" : "Set nickname?",
                    clear ? "Everyone in this chat will see " + who + " under their own name again."
                            : "Everyone in this chat will see “" + name + "” as the name for " + who + ".",
                    clear ? "Clear" : "Set");
        }

        static Command add(String thread, List<String> ids) {
            return of(ADD, thread, "", ids.toArray(new String[0]), 0);
        }

        static Command remove(String thread, String id, String who) {
            return of(REMOVE, thread, "", new String[]{ id }, 0).asking("Remove " + who + "?",
                    "They stop receiving messages from this group, and the group can see that you removed them. "
                            + "Adding them again does not undo that.", "Remove");
        }

        static Command leave(String thread) {
            return of(LEAVE, thread, "", new String[0], 0).asking("Leave this group?",
                    "Everyone in it can see that you left. You stop receiving its messages, and you cannot "
                            + "return unless someone in the group adds you. The chat stays in your list.", "Leave");
        }

        /** An encrypted one-to-one chat's setting, {@code seconds} long or 0 for off; the name carries it. */
        static Command disappearing(String thread, int seconds) {
            return of(DISAPPEARING, thread, Integer.toString(seconds), new String[0], 0).asking(
                    seconds == 0 ? "Turn off disappearing messages?" : "Turn on disappearing messages?",
                    seconds == 0 ? "New messages will no longer disappear, for everyone in the chat."
                            : "New messages will disappear for everyone in the chat " + ExpiryRules.length(seconds)
                                    + " after they\u2019ve been sent.",
                    seconds == 0 ? "Turn off" : "Turn on");
        }

        /** A plain chat's message: the server removes it for the account. */
        static Command removeMessage(String thread, String id) {
            return of(REMOVE_MESSAGE, thread, "", new String[]{ id }, 0).asking("Remove for you?",
                    "This removes the message from your account on all your devices. Other people keep their copy. "
                            + "You can\u2019t undo this.", "Remove");
        }

        /**
         * An encrypted chat's message. {@code tell} says our other devices are told of it;
         * {@code others} is 0 when the account is known to have none.
         */
        static Command removeSealed(String thread, String id, boolean tell, int others) {
            return of(REMOVE_LOCAL, thread, tell ? TELL : "", new String[]{ id }, 0).asking(
                    tell ? "Remove for you?" : "Remove from this device?",
                    (tell ? "This will remove the message from your devices. Other chat members will still be able "
                            + "to see it."
                            : "This removes the message only from this device." + keeps(others)
                                    + " Other people keep their copy.") + " You can\u2019t undo this.", "Remove");
        }

        /**
         * "Delete chat" for an encrypted chat. {@code who} names it; {@code tell} and {@code others} are
         * as for {@link #removeSealed}.
         */
        static Command deleteSealed(String thread, String who, boolean tell, int others, boolean stillInGroup,
                boolean canLeave) {
            String message = (who.isEmpty() ? "This chat" : "\u201C" + who + "\u201D")
                    + (tell ? " will be deleted on your devices, not for others."
                            : " will be deleted on this device only, not for others." + keeps(others))
                    + " It cannot be undone.";
            if (stillInGroup) message += " It does not leave the group: you stay a member and a new message "
                    + "can bring the chat back.";
            if (stillInGroup && canLeave) message += " To leave, use Leave group first.";
            return of(DELETE_SEALED, thread, tell ? TELL : "", new String[0], 0).asking("Delete chat?", message,
                    "Delete");
        }

        private static String keeps(int others) { return others == 0 ? "" : " Your other devices keep it."; }

        /** Whether an encrypted removal or deletion is to be told to our other devices. */
        boolean tells() { return (action == REMOVE_LOCAL || action == DELETE_SEALED) && TELL.equals(name); }

        /** {@code canLeave} is false where leaving is not offered, as for a held chat. */
        static Command delete(String thread, boolean stillInGroup, boolean canLeave) {
            String message = "This removes the chat and its history from your account on all your devices. "
                    + "It cannot be undone. Other people keep their copy.";
            if (stillInGroup) message += " It does not leave the group: you stay a member and a new message "
                    + "can bring the chat back.";
            if (stillInGroup && canLeave) message += " To leave, use Leave group first.";
            return of(DELETE, thread, "", new String[0], 0).asking("Delete this chat?", message, "Delete");
        }

        static Command accept(String thread) {
            return of(ACCEPT, thread, "", new String[0], 0);
        }

        static Command block(String thread, String who) {
            return of(BLOCK, thread, "", new String[0], 0).asking("Block " + who + "?",
                    "They are blocked on your account, on all your devices. You cannot reply to them until you "
                            + "unblock them from chat options.", "Block");
        }

        static Command unblock(String thread) {
            return of(UNBLOCK, thread, "", new String[0], 0);
        }

        static Command restrict(String thread, String who) {
            return of(RESTRICT, thread, "", new String[0], 0).asking("Restrict " + who + "?",
                    "Your chat with them will be removed from your inbox and you won\u2019t receive notifications "
                            + "if they message you. We won\u2019t tell them you restricted them.", "Restrict").about(who);
        }

        static Command unrestrict(String thread, String who) {
            return of(UNRESTRICT, thread, "", new String[0], 0).asking("Unrestrict " + who + "?",
                    "Your chat with them will be moved back to your inbox and notifications will be unmuted.",
                    "Unrestrict").about(who);
        }

        /** From the list of restricted people, where there may be no chat. */
        static Command unrestrictPerson(String id, String who) {
            return of(UNRESTRICT_PERSON, "", "", new String[]{ id }, 0).asking("Unrestrict " + who + "?",
                    "Your chat with them will be moved back to your inbox and notifications will be unmuted.",
                    "Unrestrict").about(who);
        }

        /** {@code who} and {@code where} name the person whose card goes and the chat it goes into. */
        static Command shareContact(String thread, String id, String who, String where) {
            return of(SHARE_CONTACT, thread, "", new String[]{ id }, 0).asking("Share contact",
                    "Send " + who + "’s contact to " + where + "? Everyone in the chat can see it. It is not "
                            + "end-to-end encrypted.", "Send");
        }

        /** From the list of blocked people, where there may be no chat. */
        static Command unblockPerson(String id, String who) {
            return of(UNBLOCK_PERSON, "", "", new String[]{ id }, 0).asking("Unblock " + who + "?",
                    "Are you sure you want to unblock " + who + " on Messenger?", "Unblock");
        }

        static Command mute(String thread, long until) {
            return of(MUTE, thread, "", new String[0], until);
        }

        static Command create(List<String> ids, List<String> names) {
            return of(CREATE, "", "", ids.toArray(new String[0]), 0).asking("Create this group?",
                    "A new group with you and " + String.join(", ", names) + ". They will see it. No message "
                            + "is sent. You can leave it later, but you cannot undo creating it.", "Create group");
        }
    }

    interface Port {
        boolean online();
        boolean sendingAllowed();
        /** Queues off the main thread, then delivers a request number, or 0 when nothing was queued. */
        void request(Command command, LongConsumer done);
        /**
         * Removes an encrypted message or chat from this device, and queues word of it to our other
         * devices when the command {@link Command#tells tells}. Delivers 0 when nothing was removed, a
         * negative number when nobody is being told, else the request number.
         */
        void removeSealed(Command command, LongConsumer done);
        String state(long request);
        String created(long request);
        /** Whether a new group's chat has been saved. */
        void saved(String thread, Consumer<Boolean> done);
    }

    interface Screen {
        /** Ask before sending; exactly one of the two runs, also when the question cannot be shown. */
        void confirm(Command command, Runnable yes, Runnable no);
        /** An encrypted removal or deletion has happened here; telling the others may still be open. */
        default void removedHere(Command command) {}
        /** A short notice while nothing has an outcome yet. */
        void status(String text);
        /** {@code opened} is a new group's saved chat, else null. */
        void finished(Command command, Outcome outcome, String opened);
    }

    private final Port port;
    private final NewMessageFlow.Timer timer;
    private final Screen screen;
    private Runnable poll;
    private boolean busy, closed;

    ChatManageFlow(Port port, NewMessageFlow.Timer timer, Screen screen) {
        this.port = port;
        this.timer = timer;
        this.screen = screen;
    }

    static String text(Outcome outcome) {
        switch (outcome) {
            case DONE: return DONE;
            case PARTIAL: return PARTIAL;
            case FAILED: return FAILED;
            case GONE: return GONE;
            default: return UNKNOWN;
        }
    }

    /** As {@link #text(Outcome)}, saying for an archive or unarchive what could not be told. */
    static String text(Command command, Outcome outcome) {
        if (outcome == Outcome.UNKNOWN && command.action == ARCHIVE) return ARCHIVE_UNKNOWN;
        if (outcome == Outcome.UNKNOWN && command.action == UNARCHIVE) return UNARCHIVE_UNKNOWN;
        if (outcome == Outcome.UNKNOWN && command.action == RESTRICT) return RESTRICT_UNKNOWN;
        return text(outcome);
    }

    /**
     * What an encrypted removal or deletion came to. {@code PARTIAL} is one made here that our other
     * devices were not told, {@code UNKNOWN} one they may not have been.
     */
    static String sealedText(Command command, Outcome outcome) {
        boolean chat = command.action == DELETE_SEALED;
        switch (outcome) {
            case DONE:
                if (chat) return "Chat deleted";
                return command.tells() ? "Removed for you" : "Removed from this device";
            case PARTIAL: return chat ? DELETED_UNTOLD : REMOVED_UNTOLD;
            case UNKNOWN: return chat ? DELETED_UNKNOWN : REMOVED_UNKNOWN;
            default: return chat ? "Couldn\u2019t delete this chat." : "Couldn\u2019t remove this message.";
        }
    }

    /** What a confirmed restriction or its end says, or null for any other command. */
    static String restrictionDone(Command command) {
        if (command.action == RESTRICT) return String.format(RESTRICTED_DONE, command.who);
        return command.action == UNRESTRICT || command.action == UNRESTRICT_PERSON
                ? String.format(UNRESTRICTED_DONE, command.who) : null;
    }

    /**
     * The press that marked a chat unread on this device, taken to the account where that can be
     * done: at most one request, and the device's mark stays whatever happens. Nothing is asked for
     * a restricted person's chat.
     */
    void markUnread(String thread, Chat chat) {
        if (closed || chat == null || chat.held() || !chat.known()) return;
        String kept = chat.restricted ? UNREAD_RESTRICTED : !port.sendingAllowed() ? UNREAD_SENDING_OFF
                : !port.online() ? UNREAD_OFFLINE : null;
        if (kept != null) screen.status(kept);
        else start(Command.markUnread(thread), null);
    }

    /**
     * The second line of a member's row: the saved name under a nickname, and in a plain group that
     * the person is an admin. Empty when there is nothing to add.
     */
    static String underName(Member member, String account, boolean plain) {
        String name = member.nickname.isEmpty() ? "" : member.id.equals(account) ? "You" : member.name;
        if (!plain || !member.admin) return name;
        return name.isEmpty() ? "Admin" : name + " \u00B7 Admin";
    }

    /**
     * Whether a change of admin may still be asked for, from the chat as saved now. {@code shown} is
     * the role the list drew. Null when it may; else what to say.
     */
    static String staleRole(Chat now, String id, boolean shown) {
        if (now == null || !now.runsGroup()) return LIST_STALE;
        for (Member one : now.members)
            if (one.id.equals(id)) return one.admin == shown ? null : LIST_STALE;
        return LIST_STALE;
    }

    /**
     * As {@link #staleRole}, for the approval setting: {@code shown} is how the screen drew it. Null
     * when it may be switched; else what to say.
     */
    static String staleApproval(Chat now, Boolean shown) {
        if (now == null || !now.runsGroup() || shown == null || !shown.equals(now.approval)) return SETTING_STALE;
        return null;
    }

    /**
     * As {@link #staleApproval}, for the invite link: {@code shown} is the link the screen drew. Null
     * when it may be reset; else what to say.
     */
    static String staleInvite(Chat now, String shown) {
        if (now == null || !now.runsGroup() || shown == null || shown.isEmpty() || !shown.equals(now.invite))
            return SETTING_STALE;
        return null;
    }

    private boolean ready() {
        String refusal = !port.sendingAllowed() ? SENDING_OFF : !port.online() ? OFFLINE : null;
        if (refusal != null) screen.status(refusal);
        return refusal == null;
    }

    /** Whether a choice can be offered now; says why when it cannot. */
    boolean offer() {
        if (closed) return false;
        if (busy) {
            screen.status(BUSY);
            return false;
        }
        return ready();
    }

    /** {@code queued} runs once the command has been accepted, for a screen that should then close. */
    void start(Command command, Runnable queued) {
        if (closed) return;
        if (busy) {
            screen.status(BUSY);
            return;
        }
        // Removing from this device needs no connection and no switch.
        if (!sealed(command) && !ready()) return;
        busy = true;
        if (command.title == null) {
            send(command, queued);
            return;
        }
        boolean[] answered = { false };
        screen.confirm(command, () -> {
            if (answered[0] || closed) return;
            answered[0] = true;
            send(command, queued);
        }, () -> {
            if (answered[0]) return;
            answered[0] = true;
            busy = false;
        });
    }

    private void send(Command command, Runnable queued) {
        if (sealed(command)) {
            port.removeSealed(command, request -> {
                if (closed) return;
                if (request == 0) {
                    finish(command, Outcome.FAILED, null);
                    return;
                }
                screen.removedHere(command);
                if (request < 0) finish(command, command.tells() ? Outcome.PARTIAL : Outcome.DONE, null);
                else await(command, request, timer.now() + TIMEOUT_MS);
            });
            return;
        }
        // The switch or the connection may have changed while the question was open.
        if (!ready()) {
            busy = false;
            return;
        }
        port.request(command, request -> {
            if (closed) return;
            if (request == 0) {
                busy = false;
                screen.status(REFUSED);
                return;
            }
            if (queued != null) queued.run();
            screen.status(SENDING);
            await(command, request, timer.now() + (command.action == PHOTO ? PHOTO_TIMEOUT_MS : TIMEOUT_MS));
        });
    }

    private static boolean sealed(Command command) {
        return command.action == REMOVE_LOCAL || command.action == DELETE_SEALED;
    }

    /** One removal or disappearing setting in an outbox. A stale snapshot can predate the request. */
    static String removalState(NativeSendFlow.Outcome result) {
        if (result == null || !NativeE2eeText.sendIsFinal(result.state)) return "sent";
        if ("confirmed".equals(result.state)) return "done";
        return "not_sent".equals(result.state) || "rejected".equals(result.state) ? "failed" : "unknown";
    }

    private void await(Command command, long request, long deadline) {
        poll = () -> {
            if (closed) return;
            String state = port.state(request);
            if (("queued".equals(state) || "sent".equals(state)) && timer.now() < deadline) {
                timer.post(poll, POLL_MS);
                return;
            }
            // "absent" means the session that took the command is gone, so its fate is not known.
            Outcome outcome = "done".equals(state) ? Outcome.DONE
                    : "gone".equals(state) ? Outcome.GONE
                    : "partial".equals(state) ? Outcome.PARTIAL
                    : "failed".equals(state) ? Outcome.FAILED : Outcome.UNKNOWN;
            // It is gone here whatever became of the word to our other devices.
            if (sealed(command) && outcome == Outcome.FAILED) outcome = Outcome.PARTIAL;
            String created = outcome == Outcome.DONE && command.action == CREATE ? port.created(request) : null;
            if (created != null) awaitSaved(command, created, timer.now() + SAVED_TIMEOUT_MS);
            else finish(command, outcome, null);
        };
        timer.post(poll, POLL_MS);
    }

    private void awaitSaved(Command command, String thread, long deadline) {
        port.saved(thread, saved -> {
            if (closed) return;
            if (saved) {
                finish(command, Outcome.DONE, thread);
            } else if (timer.now() >= deadline) {
                finish(command, Outcome.DONE, null);
            } else {
                poll = () -> awaitSaved(command, thread, deadline);
                timer.post(poll, POLL_MS);
            }
        });
    }

    private void finish(Command command, Outcome outcome, String opened) {
        busy = false;
        screen.finished(command, outcome, opened);
    }

    void close() {
        closed = true;
        if (poll != null) timer.cancel(poll);
        poll = null;
    }
}
