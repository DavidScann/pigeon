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
    /** These two actions use the message APIs, never the native chat-management command numbers. */
    static final int REMOVE_MESSAGE = 11, REMOVE_LOCAL = 12;
    /** Also a number in {@code web_connector/manage.rs}. */
    static final int NICKNAME = 13, QUICK_EMOJI = 14, THEME = 16;
    /** A group photo is queued by its own native call, with its bytes. */
    static final int PHOTO = 15;
    /** Also numbers in {@code web_connector/manage.rs}; the command's name is the message ID. */
    static final int PIN = 17, UNPIN = 18;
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

    /** {@code PARTIAL} is an add that only some of the people were part of. */
    enum Outcome { DONE, PARTIAL, FAILED, UNKNOWN }

    static final class Member {
        /** The saved name and what this chat calls the person; either can be empty. */
        final String id, name, nickname;

        Member(String id, String name, String nickname) {
            this.id = id;
            this.name = name;
            this.nickname = nickname;
        }

        /** The nickname when there is one, else the name. */
        String shown() { return nickname.isEmpty() ? name : nickname; }
    }

    /** One saved chat, as {@code NativeChatManager.infoNative} lays it out. */
    static final class Chat {
        final boolean encrypted, member, listed, blocked;
        final int kind;
        /** The folder the chat is in: inbox 0, requests 1, spam 2, archived 3, hidden 4. */
        final String folder;
        /** The other person of a one-to-one chat, or empty. */
        final String peer;
        final String name;
        final long muteUntil;
        final List<Member> members;

        private Chat(String[] v, int kind, long muteUntil, List<Member> members) {
            this.encrypted = !"0".equals(v[0]);
            this.kind = kind;
            this.member = "1".equals(v[2]);
            this.listed = "1".equals(v[3]);
            this.name = v[4];
            this.folder = v[6];
            this.peer = v[7];
            this.blocked = "1".equals(v[8]);
            this.muteUntil = muteUntil;
            this.members = members;
        }

        static Chat parse(String[] v) {
            if (v == null || v.length < 9 || v.length % 3 != 0) return null;
            try {
                List<Member> members = new ArrayList<>();
                for (int i = 9; i < v.length; i += 3) members.add(new Member(v[i], v[i + 1], v[i + 2]));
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

        /** An encrypted group the account is in: only its name, photo and members can change. */
        boolean sealedGroup() { return encrypted && kind == 16 && member; }

        boolean mutedAt(long now) { return muteUntil == MUTE_UNTIL_OFF || muteUntil > now; }

        /** Waiting in Message requests or Spam. */
        boolean request() { return "1".equals(folder) || "2".equals(folder); }

        /** Outside Chats and Archived, where it cannot be replied to. */
        boolean held() { return request() || "4".equals(folder); }

        /** A one-to-one or group, with or without encryption. */
        boolean known() { return plain() || encrypted && (kind == 15 || kind == 16); }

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

    enum Option { MEMBERS, RENAME, PHOTO, NICKNAMES, QUICK_EMOJI, THEME, MUTE, LEAVE, DELETE, ACCEPT, BLOCK, UNBLOCK }

    /** What to offer in place of the composer. A blocked person's chat elsewhere needs only the way back. */
    static List<Option> heldOptions(Chat chat) {
        if (chat != null && chat.held()) return options(chat);
        return chat != null && chat.known() && chat.blocked && !chat.peer.isEmpty()
                ? Collections.singletonList(Option.UNBLOCK) : Collections.<Option>emptyList();
    }

    static List<Option> options(Chat chat) {
        List<Option> out = new ArrayList<>();
        if (chat == null || !chat.known()) return out;
        Option block = chat.peer.isEmpty() ? null : chat.blocked ? Option.UNBLOCK : Option.BLOCK;
        if (chat.held()) {
            if (chat.request()) out.add(Option.ACCEPT);
            // Deleting an encrypted chat is not supported.
            if (chat.plain()) out.add(Option.DELETE);
            if (block != null) out.add(block);
            return out;
        }
        if (!chat.plain()) {
            if (chat.sealedGroup()) {
                out.add(Option.MEMBERS);
                out.add(Option.RENAME);
                out.add(Option.PHOTO);
                out.add(Option.LEAVE);
            }
            if (block != null) out.add(block);
            return out;
        }
        if (chat.inGroup()) {
            out.add(Option.MEMBERS);
            out.add(Option.RENAME);
            out.add(Option.PHOTO);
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
        if (chat.inGroup()) out.add(Option.LEAVE);
        if (block != null) out.add(block);
        out.add(Option.DELETE);
        return out;
    }

    /** What to send, and the question asked first. A null title sends without asking. */
    static final class Command {
        final int action;
        final String thread, name, title, message, button;
        final String[] ids;
        final long muteUntil;
        /** A group photo's JPEG, or null. */
        final byte[] photo;

        private Command(int action, String thread, String name, String[] ids, long muteUntil, byte[] photo,
                String title, String message, String button) {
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
            return new Command(action, thread, name, ids, muteUntil, null, null, null, null);
        }

        private Command asking(String title, String message, String button) {
            return new Command(action, thread, name, ids, muteUntil, photo, title, message, button);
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
                    "Change photo");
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

        static Command removeMessage(String thread, String id, boolean deviceOnly) {
            return of(deviceOnly ? REMOVE_LOCAL : REMOVE_MESSAGE, thread, "", new String[]{ id }, 0)
                    .asking(deviceOnly ? "Remove from this device?" : "Remove for you?",
                            (deviceOnly ? "This removes the message only from this device. Your other devices keep it."
                                    : "This removes the message from your account on all your devices.")
                            + " Other people keep their copy. You can’t undo this.", "Remove");
        }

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
        void removeLocal(String thread, String id, Consumer<Boolean> done);
        String state(long request);
        String created(long request);
        /** Whether a new group's chat has been saved. */
        void saved(String thread, Consumer<Boolean> done);
    }

    interface Screen {
        /** Ask before sending; exactly one of the two runs, also when the question cannot be shown. */
        void confirm(Command command, Runnable yes, Runnable no);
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
            default: return UNKNOWN;
        }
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
        if (command.action != REMOVE_LOCAL && !ready()) return;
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
        if (command.action == REMOVE_LOCAL) {
            port.removeLocal(command.thread, command.ids[0], removed -> {
                if (!closed) finish(command, removed ? Outcome.DONE : Outcome.FAILED, null);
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

    /** One removal in the plain outbox. A stale snapshot can predate the request. */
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
                    : "partial".equals(state) ? Outcome.PARTIAL
                    : "failed".equals(state) ? Outcome.FAILED : Outcome.UNKNOWN;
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
