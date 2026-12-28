package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.function.Consumer;
import java.util.function.LongConsumer;

/** Chat management: what is offered, what is asked, the sending switch, outcomes, and one command at a time. */
public final class ChatManageFlowTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static final class Harness implements ChatManageFlow.Port, NewMessageFlow.Timer, ChatManageFlow.Screen {
        private static final class Task {
            final Runnable run;
            final long at;
            Task(Runnable run, long at) { this.run = run; this.at = at; }
        }

        final List<Task> tasks = new ArrayList<>();
        final List<ChatManageFlow.Command> sent = new ArrayList<>();
        final List<String> statuses = new ArrayList<>(), opened = new ArrayList<>();
        final List<ChatManageFlow.Outcome> outcomes = new ArrayList<>();
        long now, number = 1;
        boolean online = true, sending = true, saved;
        String state = "sent", created;
        int questions, closed;
        Runnable yes, no;
        LongConsumer pending;
        final List<String> local = new ArrayList<>(), gone = new ArrayList<>();
        /** What the next encrypted removal comes to: 0 nothing, -1 here only, else a request number. */
        long removal;
        public void removeSealed(ChatManageFlow.Command command, LongConsumer done) {
            local.add(command.thread + "|" + String.join(",", command.ids) + "|" + command.tells());
            done.accept(removal);
        }
        @Override public void removedHere(ChatManageFlow.Command command) { gone.add(command.thread); }
        final ChatManageFlow flow = new ChatManageFlow(this, this, this);

        public long now() { return now; }
        public void post(Runnable task, long delay) { tasks.add(new Task(task, now + delay)); }
        public void cancel(Runnable task) { tasks.removeIf(t -> t.run == task); }

        void advance(long ms) {
            long until = now + ms;
            while (true) {
                Task next = null;
                for (Task t : tasks) if (t.at <= until && (next == null || t.at < next.at)) next = t;
                if (next == null) break;
                tasks.remove(next);
                now = next.at;
                next.run.run();
            }
            now = until;
        }

        public boolean online() { return online; }
        public boolean sendingAllowed() { return sending; }
        public void request(ChatManageFlow.Command command, LongConsumer done) {
            sent.add(command);
            pending = done;
        }
        public String state(long request) { return state; }
        public String created(long request) { return created; }
        public void saved(String thread, Consumer<Boolean> done) { done.accept(saved); }
        public void confirm(ChatManageFlow.Command command, Runnable yes, Runnable no) {
            questions++;
            this.yes = yes;
            this.no = no;
        }
        public void status(String text) { statuses.add(text); }
        public void finished(ChatManageFlow.Command command, ChatManageFlow.Outcome outcome, String chat) {
            outcomes.add(outcome);
            opened.add(chat);
        }

        String last() { return statuses.isEmpty() ? null : statuses.get(statuses.size() - 1); }
        void start(ChatManageFlow.Command command) { flow.start(command, () -> closed++); }
        /** Say yes to the question, if any, and let the session take the command. */
        void accept() {
            if (yes != null) yes.run();
            pending.accept(number);
        }
    }

    private static String[] chat(String encrypted, String kind, String member, String listed) {
        return new String[]{ encrypted, kind, member, listed, "Synthetic", "0", "0", "", "0", "0", "", "", "0", "13 14 16 19 20", "0",
                "7", "", "", "0", "8", "Sam Sample", "", "0" };
    }

    /** A one-to-one with person 8, in the given folder. */
    private static ChatManageFlow.Chat direct(String encrypted, String kind, String folder, String blocked) {
        return ChatManageFlow.Chat.parse(new String[]{ encrypted, kind, "1", "1", "Synthetic", "0", folder, "8",
                blocked, "0", "", "", "0", "13 14 16 19 20", "0", "7", "", "", "0", "8", "Sam Sample", "", "0" });
    }

    private static List<ChatManageFlow.Option> options(String encrypted, String kind, String member, String listed) {
        return ChatManageFlow.options(ChatManageFlow.Chat.parse(chat(encrypted, kind, member, listed)));
    }

    private static List<ChatManageFlow.Command> asked() {
        return Arrays.asList(
                ChatManageFlow.Command.rename("42", "Trip"),
                ChatManageFlow.Command.remove("42", "8", "Sam"),
                ChatManageFlow.Command.leave("42"),
                ChatManageFlow.Command.delete("42", true, true),
                ChatManageFlow.Command.create(Arrays.asList("8", "9"), Arrays.asList("Sam", "Alex")));
    }

    private static void whatIsOffered() {
        for (String kind : new String[]{ "1", "2" })
            check(options("1", kind, "1", "1").isEmpty(), "a plain kind marked encrypted offers nothing");
        check(options("1", "15", "1", "1").equals(Arrays.asList(ChatManageFlow.Option.QUICK_EMOJI,
                ChatManageFlow.Option.THEME, ChatManageFlow.Option.ARCHIVE, ChatManageFlow.Option.DELETE)),
                "an encrypted one-to-one without a peer has no one to name or block");
        check(options("1", "16", "1", "1").equals(Arrays.asList(ChatManageFlow.Option.MEMBERS,
                ChatManageFlow.Option.RENAME, ChatManageFlow.Option.PHOTO, ChatManageFlow.Option.QUICK_EMOJI,
                ChatManageFlow.Option.THEME, ChatManageFlow.Option.ARCHIVE, ChatManageFlow.Option.LEAVE,
                ChatManageFlow.Option.DELETE)),
                "an encrypted group offers its settings and delete");
        check(options("1", "16", "0", "1").equals(Arrays.asList(ChatManageFlow.Option.ARCHIVE,
                ChatManageFlow.Option.DELETE)), "a left encrypted group can be put away or deleted");
        check(!options("1", "15", "1", "0").contains(ChatManageFlow.Option.DELETE),
                "a one-to-one whose people are not saved cannot be named to our other devices");
        for (String folder : new String[]{ "1", "2", "4" }) {
            List<ChatManageFlow.Option> held = ChatManageFlow.options(ChatManageFlow.Chat.parse(new String[]{
                    "1", "16", "1", "1", "Synthetic", "0", folder, "", "0", "0" , "", "", "0", "13 14 16 19 20", "0"}));
            check(held.equals("4".equals(folder) ? Arrays.asList(ChatManageFlow.Option.DELETE)
                    : Arrays.asList(ChatManageFlow.Option.ACCEPT, ChatManageFlow.Option.DELETE)),
                    "a held encrypted group");
        }
        check(options("0", "3", "1", "1").isEmpty() && ChatManageFlow.options(null).isEmpty(), "unknown kinds");
        check(options("0", "2", "1", "1").equals(Arrays.asList(ChatManageFlow.Option.MEMBERS,
                ChatManageFlow.Option.RENAME, ChatManageFlow.Option.PHOTO, ChatManageFlow.Option.QUICK_EMOJI,
                ChatManageFlow.Option.THEME, ChatManageFlow.Option.MUTE, ChatManageFlow.Option.ARCHIVE,
                ChatManageFlow.Option.LEAVE, ChatManageFlow.Option.DELETE)), "a group has no one to block");
        check(options("0", "2", "0", "1").equals(Arrays.asList(ChatManageFlow.Option.ARCHIVE,
                ChatManageFlow.Option.DELETE)), "a left group");
        check(options("0", "1", "1", "1").equals(Arrays.asList(ChatManageFlow.Option.QUICK_EMOJI,
                ChatManageFlow.Option.THEME, ChatManageFlow.Option.MUTE, ChatManageFlow.Option.ARCHIVE,
                ChatManageFlow.Option.DELETE)),
                "one-to-one without a peer, and no photo of its own");
        check(options("0", "1", "0", "0").contains(ChatManageFlow.Option.MUTE), "no saved member list");
        ChatManageFlow.Chat parsed = ChatManageFlow.Chat.parse(chat("0", "2", "1", "1"));
        check(parsed.members.size() == 2 && "Sam Sample".equals(parsed.members.get(1).name), "members");
        check(!parsed.mutedAt(1), "not muted");
        check(ChatManageFlow.Chat.parse(null) == null && ChatManageFlow.Chat.parse(new String[]{ "0" }) == null
                && ChatManageFlow.Chat.parse(new String[]{ "0", "x", "1", "1", "", "0", "0", "", "0", "0" , "", "", "0", "13 14 16 19 20", "0"}) == null
                // Members come in fours: a row in the old layout is not half read.
                && ChatManageFlow.Chat.parse(new String[]{ "0", "2", "1", "1", "", "0", "0", "", "0", "0", "", "", "0", "13 14 16 19 20", "0",
                        "8", "Sam", "" }) == null
                && ChatManageFlow.Chat.parse(new String[]{ "0", "1", "1", "1", "", "0" }) == null, "malformed");
    }

    private static void heldChatsOfferOnlyAcceptDeleteAndBlock() {
        ChatManageFlow.Option accept = ChatManageFlow.Option.ACCEPT, delete = ChatManageFlow.Option.DELETE,
                block = ChatManageFlow.Option.BLOCK, restrict = ChatManageFlow.Option.RESTRICT, unblock = ChatManageFlow.Option.UNBLOCK,
                mute = ChatManageFlow.Option.MUTE,
                nicknames = ChatManageFlow.Option.NICKNAMES,
                emoji = ChatManageFlow.Option.QUICK_EMOJI,
                theme = ChatManageFlow.Option.THEME;
        for (String folder : new String[]{ "1", "2" }) {
            check(ChatManageFlow.options(direct("0", "1", folder, "0"))
                    .equals(Arrays.asList(accept, delete, block)), "a request");
            check(ChatManageFlow.options(direct("0", "1", folder, "1"))
                    .equals(Arrays.asList(accept, delete, unblock)), "a blocked request");
            check(ChatManageFlow.options(direct("1", "15", folder, "0"))
                    .equals(Arrays.asList(accept, delete, block)), "an encrypted request");
            ChatManageFlow.Chat group = ChatManageFlow.Chat.parse(new String[]{ "0", "2", "1", "1", "Synthetic",
                    "0", folder, "", "0", "0" , "", "", "0", "13 14 16 19 20", "0"});
            check(ChatManageFlow.options(group).equals(Arrays.asList(accept, delete)), "a group request");
        }
        check(ChatManageFlow.options(direct("0", "1", "4", "0")).equals(Arrays.asList(delete, block)),
                "a hidden chat is not a request");
        for (String folder : new String[]{ "0", "3" }) {
            ChatManageFlow.Option away = "0".equals(folder) ? ChatManageFlow.Option.ARCHIVE
                    : ChatManageFlow.Option.UNARCHIVE;
            check(ChatManageFlow.options(direct("0", "1", folder, "0"))
                    .equals(Arrays.asList(nicknames, emoji, theme, mute, away, restrict, block, delete)), "chats and archived");
            check(ChatManageFlow.options(direct("0", "1", folder, "1"))
                    .equals(Arrays.asList(nicknames, mute, away, unblock, delete)), "blocked in chats");
            check(ChatManageFlow.options(direct("1", "15", folder, "0"))
                    .equals(Arrays.asList(nicknames, emoji, theme, away, restrict, block, delete)), "encrypted one-to-one");
            check(ChatManageFlow.options(direct("1", "15", folder, "1"))
                    .equals(Arrays.asList(nicknames, away, unblock, delete)), "blocked encrypted one-to-one");
        }
        check(ChatManageFlow.heldOptions(direct("0", "1", "1", "0")).equals(Arrays.asList(accept, delete, block))
                && ChatManageFlow.heldOptions(direct("0", "1", "0", "1")).equals(Arrays.asList(unblock))
                && ChatManageFlow.heldOptions(direct("1", "15", "0", "1")).equals(Arrays.asList(unblock))
                && ChatManageFlow.heldOptions(direct("0", "1", "0", "0")).isEmpty()
                && ChatManageFlow.heldOptions(null).isEmpty(), "in place of the composer");
        check("Sam Sample".equals(direct("0", "1", "1", "0").who()), "the other person is named");
        ChatManageFlow.Chat unnamed = ChatManageFlow.Chat.parse(new String[]{ "0", "1", "1", "0", "", "0", "1",
                "8", "0", "0" , "", "", "0", "13 14 16 19 20", "0"});
        check("this person".equals(unnamed.who()), "nobody is named without a name");
    }

    private static void acceptAndBlock() {
        ChatManageFlow.Command block = ChatManageFlow.Command.block("42", "Sam");
        check(block.action == ChatManageFlow.BLOCK && block.title.contains("Sam")
                && block.message.contains("unblock"), "block asks first");
        Harness h = new Harness();
        h.start(block);
        check(h.questions == 1 && h.sent.isEmpty(), "nothing before yes");
        h.no.run();
        check(h.sent.isEmpty(), "cancel blocks no one");
        ChatManageFlow.Command delete = ChatManageFlow.Command.delete("42", true, false);
        check(delete.title != null && delete.message.contains("does not leave")
                && !delete.message.contains("Leave group first"), "a held chat cannot be left");

        for (ChatManageFlow.Command command : Arrays.asList(ChatManageFlow.Command.accept("42"),
                ChatManageFlow.Command.unblock("42"))) {
            Harness direct = new Harness();
            direct.start(command);
            check(direct.questions == 0 && direct.sent.size() == 1, "sent without a question");
            direct.start(command);
            check(direct.sent.size() == 1 && ChatManageFlow.BUSY.equals(direct.last()), "one at a time");
            direct.pending.accept(1);
            check(ChatManageFlow.SENDING.equals(direct.last()), "shows progress");
            direct.state = "unknown";
            direct.advance(70_000);
            check(direct.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.UNKNOWN))
                    && direct.sent.size() == 1, "not resent");

            Harness off = new Harness();
            off.sending = false;
            off.start(command);
            check(off.sent.isEmpty() && ChatManageFlow.SENDING_OFF.equals(off.last()), "sending off");
        }
        check(ChatManageFlow.ACCEPT == 8 && ChatManageFlow.BLOCK == 9 && ChatManageFlow.UNBLOCK == 10
                && ChatManageFlow.Command.accept("42").action == ChatManageFlow.ACCEPT
                && ChatManageFlow.Command.unblock("42").action == ChatManageFlow.UNBLOCK, "the native numbers");
    }

    private static void eachAsksFirstAndSaysWhatOthersSee() {
        for (ChatManageFlow.Command command : asked()) {
            Harness h = new Harness();
            h.start(command);
            check(h.questions == 1 && h.sent.isEmpty() && command.title != null, "asks first");
            h.no.run();
            h.yes.run();
            check(h.sent.isEmpty() && h.tasks.isEmpty(), "cancel sends nothing");
            h.start(command);
            h.accept();
            check(h.sent.size() == 1 && h.closed == 1, "sent after yes");
        }
        List<ChatManageFlow.Command> all = asked();
        check(all.get(0).message.contains("Everyone") && all.get(1).message.contains("can see"), "visible");
        check(all.get(3).message.contains("cannot be undone")
                && all.get(3).message.contains("does not leave"), "delete is not leave");
        check(!ChatManageFlow.Command.delete("8", false, true).message.contains("leave"), "one-to-one delete");
        check(all.get(4).message.contains("Sam, Alex") && all.get(4).message.contains("cannot undo"), "create");
        Harness h = new Harness();
        h.start(ChatManageFlow.Command.mute("8", ChatManageFlow.MUTE_UNTIL_OFF));
        check(h.questions == 0 && h.sent.size() == 1, "a mute choice is its own confirmation");
    }

    private static void sendingOffOrOfflineSendsNothing() {
        for (ChatManageFlow.Command command : asked()) {
            Harness h = new Harness();
            h.sending = false;
            h.start(command);
            check(h.questions == 0 && h.sent.isEmpty()
                    && ChatManageFlow.SENDING_OFF.equals(h.last()), "sending off");

            Harness flipped = new Harness();
            flipped.start(command);
            flipped.sending = false;
            flipped.yes.run();
            flipped.no.run();
            check(flipped.sent.isEmpty() && ChatManageFlow.SENDING_OFF.equals(flipped.last()), "off while asking");
            flipped.sending = true;
            flipped.online = false;
            flipped.start(command);
            check(flipped.sent.isEmpty() && ChatManageFlow.OFFLINE.equals(flipped.last()), "offline, not stuck");
        }
    }

    private static void doubleTapsSendOnce() {
        Harness h = new Harness();
        ChatManageFlow.Command command = ChatManageFlow.Command.leave("42");
        h.start(command);
        h.start(command);
        check(h.questions == 1 && ChatManageFlow.BUSY.equals(h.last()), "one question");
        h.yes.run();
        h.yes.run();
        h.start(command);
        check(h.sent.size() == 1, "one request while queueing");
        h.pending.accept(1);
        h.start(command);
        check(h.sent.size() == 1, "one request while waiting");
        h.state = "done";
        h.advance(ChatManageFlow.POLL_MS);
        h.start(command);
        check(h.questions == 2, "free again after the outcome");

        Harness refused = new Harness();
        refused.start(command);
        refused.yes.run();
        refused.pending.accept(0);
        check(ChatManageFlow.REFUSED.equals(refused.last()) && refused.closed == 0 && refused.tasks.isEmpty(),
                "nothing queued");
        refused.start(command);
        check(refused.questions == 2, "free again after a refusal");
    }

    private static void someNotAdded() {
        Harness h = new Harness();
        h.start(ChatManageFlow.Command.add("42", Arrays.asList("8", "9")));
        h.accept();
        h.state = "partial";
        h.advance(ChatManageFlow.POLL_MS);
        check(h.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.PARTIAL)) && h.sent.size() == 1,
                "not success, and not sent again");
        check(ChatManageFlow.text(ChatManageFlow.Outcome.PARTIAL).equals(ChatManageFlow.PARTIAL)
                && !ChatManageFlow.PARTIAL.equals(ChatManageFlow.DONE)
                && ChatManageFlow.PARTIAL_TITLE.equals("Couldn't add everyone to group"), "said as partial");
    }

    private static ChatManageFlow.Outcome outcomeOf(String state, long wait) {
        Harness h = new Harness();
        h.start(ChatManageFlow.Command.mute("8", 0));
        h.accept();
        h.state = state;
        h.advance(wait);
        check(h.sent.size() == 1, "never sent again");
        return h.outcomes.isEmpty() ? null : h.outcomes.get(0);
    }

    private static void outcomes() {
        check(outcomeOf("done", 300) == ChatManageFlow.Outcome.DONE, "done");
        check(outcomeOf("failed", 300) == ChatManageFlow.Outcome.FAILED, "failed");
        check(outcomeOf("unknown", 300) == ChatManageFlow.Outcome.UNKNOWN, "unknown");
        check(outcomeOf("absent", 300) == ChatManageFlow.Outcome.UNKNOWN, "a lost session is unknown");
        check(outcomeOf("sent", 59_000) == null, "still waiting");
        check(outcomeOf("sent", 61_000) == ChatManageFlow.Outcome.UNKNOWN, "a timeout is unknown");
        check(ChatManageFlow.text(ChatManageFlow.Outcome.UNKNOWN).startsWith("Unknown")
                && !ChatManageFlow.text(ChatManageFlow.Outcome.UNKNOWN).contains("Failed"), "said as unknown");
    }

    private static void newGroupOpensOnceSaved() {
        ChatManageFlow.Command create = asked().get(4);
        Harness h = new Harness();
        h.start(create);
        h.accept();
        h.state = "done";
        h.created = "555";
        h.advance(300);
        check(h.outcomes.isEmpty(), "waits for the chat row");
        h.saved = true;
        h.advance(300);
        check(h.opened.equals(Arrays.asList("555")) && h.tasks.isEmpty(), "opens it");

        Harness late = new Harness();
        late.start(create);
        late.accept();
        late.state = "done";
        late.created = "555";
        late.advance(20_000);
        check(late.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.DONE)) && late.opened.get(0) == null,
                "done without a row");

        Harness closed = new Harness();
        closed.start(create);
        closed.accept();
        closed.flow.close();
        closed.advance(70_000);
        check(closed.outcomes.isEmpty() && closed.tasks.isEmpty(), "nothing after closing");
    }

    /** An encrypted chat offers what the session lists, and nothing the session leaves out. */
    private static void sealedSettings() {
        List<ChatManageFlow.Option> all = ChatManageFlow.options(direct("1", "15", "0", "0"));
        check(all.equals(Arrays.asList(ChatManageFlow.Option.NICKNAMES, ChatManageFlow.Option.QUICK_EMOJI,
                ChatManageFlow.Option.THEME, ChatManageFlow.Option.ARCHIVE, ChatManageFlow.Option.RESTRICT,
                ChatManageFlow.Option.BLOCK, ChatManageFlow.Option.DELETE)),
                "an encrypted one-to-one: " + all);
        String[][] without = { {"14 16 19 20", "NICKNAMES"}, {"13 16 19 20", "QUICK_EMOJI"},
                {"13 14 19 20", "THEME"}, {"13 14 16 20", "ARCHIVE"} };
        for (String[] off : without) {
            List<ChatManageFlow.Option> left = ChatManageFlow.options(sealedDirect("0", off[0]));
            List<ChatManageFlow.Option> want = new java.util.ArrayList<>(all);
            want.remove(ChatManageFlow.Option.valueOf(off[1]));
            check(left.equals(want), "one setting turned off: " + off[1] + " " + left);
        }
        check(ChatManageFlow.options(sealedDirect("3", "13 14 16 19 20")).contains(ChatManageFlow.Option.UNARCHIVE)
                && !ChatManageFlow.options(sealedDirect("3", "13 14 16 19"))
                        .contains(ChatManageFlow.Option.UNARCHIVE), "unarchive is turned off by its own number");
        // Deleting is not a setting the session lists.
        check(ChatManageFlow.options(sealedDirect("0", "")).equals(Arrays.asList(ChatManageFlow.Option.RESTRICT,
                ChatManageFlow.Option.BLOCK, ChatManageFlow.Option.DELETE)),
                "nothing listed, nothing offered");
        check(!sealedDirect("0", "113 141").offers(ChatManageFlow.NICKNAME), "a number is matched whole");
    }

    private static ChatManageFlow.Chat sealedDirect(String folder, String offered) {
        return ChatManageFlow.Chat.parse(new String[]{ "1", "15", "1", "1", "Synthetic", "0", folder, "8",
                "0", "0", "", "", "0", offered, "0", "7", "", "", "0", "8", "Sam Sample", "", "0" });
    }

    /** A one-to-one with person 8, restricted or not. */
    private static ChatManageFlow.Chat restricted(String encrypted, String kind, String folder, String blocked,
            String restricted) {
        return ChatManageFlow.Chat.parse(new String[]{ encrypted, kind, "1", "1", "Synthetic", "0", folder, "8",
                blocked, "0", "", "", "0", "13 14 16 19 20", restricted, "7", "", "", "0", "8", "Sam Sample", "", "0" });
    }

    private static void restrictions() {
        check(ChatManageFlow.RESTRICT == 28 && ChatManageFlow.UNRESTRICT == 29
                && ChatManageFlow.UNRESTRICT_PERSON == 30, "the native numbers");
        ChatManageFlow.Option restrict = ChatManageFlow.Option.RESTRICT, unrestrict = ChatManageFlow.Option.UNRESTRICT;
        for (String[] kind : new String[][]{ {"0", "1"}, {"1", "15"} }) {
            for (String folder : new String[]{ "0", "3" }) {
                List<ChatManageFlow.Option> open = ChatManageFlow.options(restricted(kind[0], kind[1], folder, "0", "0"));
                List<ChatManageFlow.Option> done = ChatManageFlow.options(restricted(kind[0], kind[1], folder, "0", "1"));
                check(open.contains(restrict) && !open.contains(unrestrict)
                        && open.indexOf(restrict) + 1 == open.indexOf(ChatManageFlow.Option.BLOCK), "beside block");
                check(done.contains(unrestrict) && !done.contains(restrict), "and its way back");
            }
            for (String folder : new String[]{ "1", "2", "4" }) {
                check(!ChatManageFlow.options(restricted(kind[0], kind[1], folder, "0", "0")).contains(restrict),
                        "nobody is newly restricted from a held chat");
                check(ChatManageFlow.options(restricted(kind[0], kind[1], folder, "0", "1")).contains(unrestrict),
                        "but can be unrestricted");
            }
            List<ChatManageFlow.Option> blocked = ChatManageFlow.options(restricted(kind[0], kind[1], "0", "1", "0"));
            check(!blocked.contains(restrict) && !blocked.contains(unrestrict), "a block wins");
        }
        for (ChatManageFlow.Chat chat : shapes())
            check(chat.kind == 1 || chat.kind == 15
                    || !ChatManageFlow.options(chat).contains(restrict), "one-to-one only");

        ChatManageFlow.Chat open = restricted("0", "1", "0", "0", "0"), done = restricted("0", "1", "0", "0", "1");
        check(ChatManageFlow.restrictedLine(open) == null && ChatManageFlow.restrictedLine(null) == null
                && "You restricted Sam Sample".equals(ChatManageFlow.restrictedLine(done))
                && ChatManageFlow.restrictedLine(restricted("0", "1", "1", "0", "1")) == null, "the line in the chat");

        for (ChatManageFlow.Command command : Arrays.asList(
                ChatManageFlow.Command.chosen(restrict, "42", open),
                ChatManageFlow.Command.chosen(unrestrict, "42", done),
                ChatManageFlow.Command.unrestrictPerson("8", "Sam Sample"))) {
            check(command.title.contains("Sam Sample") && command.title.endsWith("?"), "the question names them");
            Harness h = new Harness();
            h.start(command);
            check(h.questions == 1 && h.sent.isEmpty(), "asked before anything leaves");
            h.no.run();
            check(h.sent.isEmpty(), "Cancel sends nothing");
            h.start(command);
            h.yes.run();
            h.yes.run();
            check(h.sent.size() == 1 && h.sent.get(0).action == command.action, "one tap, one request");
            h.pending.accept(1);
            h.advance(70_000);
            check(h.sent.size() == 1, "not repeated without an answer");
        }
        ChatManageFlow.Command asked = ChatManageFlow.Command.chosen(restrict, "42", open);
        check(asked.action == ChatManageFlow.RESTRICT && asked.ids.length == 0
                && asked.message.contains("won\u2019t tell them"), "says they are not told");
        check("Sam Sample is restricted.".equals(ChatManageFlow.restrictionDone(asked))
                && "Sam Sample is unrestricted.".equals(ChatManageFlow.restrictionDone(
                        ChatManageFlow.Command.unrestrictPerson("8", "Sam Sample")))
                && ChatManageFlow.restrictionDone(ChatManageFlow.Command.block("42", "Sam")) == null, "said when done");
        check(ChatManageFlow.RESTRICT_UNKNOWN.equals(ChatManageFlow.text(asked, ChatManageFlow.Outcome.UNKNOWN))
                && ChatManageFlow.FAILED.equals(ChatManageFlow.text(asked, ChatManageFlow.Outcome.FAILED)),
                "no clear answer");
    }

    private static void contactCardsAndUnblocking() {
        ChatManageFlow.Command share = ChatManageFlow.Command.shareContact("42", "8", "Sam Sample", "Trip");
        check(ChatManageFlow.SHARE_CONTACT == 26 && share.action == 26 && share.thread.equals("42")
                && share.ids.length == 1 && share.ids[0].equals("8"), "the card's native fields");
        check(share.message.contains("Sam Sample") && share.message.contains("Trip"), "names both");
        ChatManageFlow.Command unblock = ChatManageFlow.Command.unblockPerson("8", "Sam Sample");
        check(ChatManageFlow.UNBLOCK_PERSON == 27 && unblock.action == 27 && unblock.ids.length == 1
                && unblock.ids[0].equals("8") && unblock.title.concat(unblock.message).contains("Sam Sample"),
                "unblocking names the person");
        for (ChatManageFlow.Command command : Arrays.asList(share, unblock)) {
            Harness off = new Harness();
            off.sending = false;
            off.start(command);
            check(off.questions == 0 && off.sent.isEmpty(), "sending off");
            Harness h = new Harness();
            h.start(command);
            check(h.questions == 1 && h.sent.isEmpty(), "asks first");
            h.no.run();
            h.yes.run();
            check(h.sent.isEmpty(), "cancel sends nothing");
            h.start(command);
            h.accept();
            h.yes.run();
            h.start(command);
            h.state = "unknown";
            h.advance(70_000);
            check(h.sent.size() == 1 && h.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.UNKNOWN)),
                    "sent once, an unknown result stays unknown");
        }
    }

    private static void messageRemoval() {
        ChatManageFlow.Command local = ChatManageFlow.Command.removeSealed("42", "m1", false, 1);
        ChatManageFlow.Command everywhere = ChatManageFlow.Command.removeSealed("42", "m1", true, 1);
        ChatManageFlow.Command account = ChatManageFlow.Command.removeMessage("42", "m2");
        check(local.message.contains("only from this device") && local.message.contains("other devices keep it")
                && everywhere.title.equals("Remove for you?") && everywhere.message.contains("from your devices")
                && everywhere.message.contains("still be able to see it")
                && account.message.contains("all your devices") && account.message.contains("Other people keep")
                && local.message.contains("Other people keep"), "confirmation explains exactly which copies are affected");
        check(!ChatManageFlow.Command.removeSealed("42", "m1", false, 0).message.contains("other devices")
                && local.title.equals("Remove from this device?"), "no other device to keep it");
        Harness h = new Harness();
        h.online = h.sending = false;
        h.start(account);
        check(h.questions == 0 && h.sent.isEmpty(), "off prevents an account removal");
        h.start(local);
        check(h.questions == 1 && h.local.isEmpty(), "local confirmation while offline");
        h.no.run();
        h.yes.run();
        check(h.local.isEmpty(), "canceled confirmation cannot be reused");
        h.removal = -1;
        h.start(local);
        h.yes.run();
        h.yes.run();
        check(h.local.equals(Arrays.asList("42|m1|false")) && h.sent.isEmpty() && h.tasks.isEmpty()
                && h.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.DONE)), "one local write, no server request");
        check("Removed from this device".equals(ChatManageFlow.sealedText(local, ChatManageFlow.Outcome.DONE)),
                "says where it went from");
        h.removal = 0;
        h.start(local);
        h.yes.run();
        check(h.outcomes.get(1) == ChatManageFlow.Outcome.FAILED && h.gone.equals(Arrays.asList("42")),
                "local failure reported, and nothing said to be gone");
        h.online = h.sending = true;
        h.start(account);
        h.sending = false;
        h.yes.run();
        check(h.sent.isEmpty(), "off during confirmation stops an account removal");
        h.sending = true;
        h.start(account);
        h.accept();
        h.yes.run();
        check(h.sent.size() == 1 && h.sent.get(0).ids[0].equals("m2"), "one account request");
        h.advance(61_000);
        check(h.outcomes.get(2) == ChatManageFlow.Outcome.UNKNOWN && h.sent.size() == 1, "no repeat on timeout");
        check(ChatManageFlow.removalState(null).equals("sent"), "before the snapshot catches up");
        for (String[] pair : new String[][]{{"queued","sent"},{"sending","sent"},{"confirmed","done"},
                {"unconfirmed","unknown"},{"not_sent","failed"},{"rejected","failed"}})
            check(ChatManageFlow.removalState(new NativeSendFlow.Outcome(pair[0], null, 0)).equals(pair[1]), pair[0]);
    }

    private static void encryptedDeletion() {
        ChatManageFlow.Command told = ChatManageFlow.Command.deleteSealed("42", "Sam", true, 1, false, true);
        check(told.action == ChatManageFlow.DELETE_SEALED && told.tells() && told.title.equals("Delete chat?")
                && told.message.contains("\u201CSam\u201D") && told.message.contains("on your devices, not for others")
                && told.message.contains("cannot be undone"), "names the chat and says whose copies go");
        ChatManageFlow.Command here = ChatManageFlow.Command.deleteSealed("42", "Sam", false, 1, false, true);
        check(!here.tells() && here.message.contains("this device only")
                && here.message.contains("other devices keep it") && here.message.contains("cannot be undone"), "here only");
        check(!ChatManageFlow.Command.deleteSealed("42", "", false, 0, false, true).message.contains("other devices"),
                "no other device");
        check(ChatManageFlow.Command.deleteSealed("42", "Trip", true, 1, true, true).message.contains("does not leave")
                && ChatManageFlow.Command.deleteSealed("42", "Trip", true, 1, true, false).message.endsWith("back."),
                "a member stays one");
        // The plain delete task is never made for an encrypted chat.
        check(ChatManageFlow.Command.chosen(ChatManageFlow.Option.DELETE, "42", direct("1", "15", "0", "0")) == null,
                "not the plain task");

        // What the request came to, and what became of the word to our other devices.
        for (String[] pair : new String[][]{{"done", "DONE"}, {"failed", "PARTIAL"}, {"unknown", "UNKNOWN"},
                {"absent", "UNKNOWN"}}) {
            Harness h = new Harness();
            h.removal = 7;
            h.start(told);
            h.yes.run();
            h.yes.run();
            check(h.gone.equals(Arrays.asList("42")) && h.outcomes.isEmpty(), "gone here before the answer");
            h.state = pair[0];
            h.advance(1_000);
            check(h.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.valueOf(pair[1]))) && h.local.size() == 1
                    && h.sent.isEmpty(), "asked once: " + pair[0]);
        }
        Harness h = new Harness();
        h.removal = -1;
        h.online = h.sending = false;
        h.start(here);
        h.yes.run();
        h.start(told);
        h.yes.run();
        check(h.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.DONE, ChatManageFlow.Outcome.PARTIAL))
                && h.local.equals(Arrays.asList("42||false", "42||true")) && h.sent.isEmpty() && h.tasks.isEmpty(),
                "deleted while offline with sending off; a question that promised word says none went");
        check("Chat deleted".equals(ChatManageFlow.sealedText(here, ChatManageFlow.Outcome.DONE))
                && ChatManageFlow.sealedText(told, ChatManageFlow.Outcome.PARTIAL).contains("weren\u2019t told")
                && ChatManageFlow.sealedText(told, ChatManageFlow.Outcome.UNKNOWN).contains("may not have been")
                && ChatManageFlow.sealedText(told, ChatManageFlow.Outcome.FAILED).contains("Couldn\u2019t delete"),
                "said in words");
        h.removal = 0;
        h.gone.clear();
        h.start(told);
        h.yes.run();
        check(h.gone.isEmpty() && h.outcomes.get(2) == ChatManageFlow.Outcome.FAILED, "nothing was removed");
    }

    private static void nicknames() {
        ChatManageFlow.Chat chat = ChatManageFlow.Chat.parse(new String[]{ "0", "1", "1", "1", "", "0", "0", "8",
                "0", "0", "", "", "0", "13 14 16 19 20", "0", "7", "Me", "", "0", "8", "Sam Sample", "Sammy", "0" });
        check("Sammy".equals(chat.who()) && "Sam Sample".equals(chat.member("8").name)
                && "Sammy".equals(chat.member("8").shown()) && "Me".equals(chat.member("7").shown()),
                "a nickname names the person and keeps the real name");
        check(ChatManageFlow.options(direct("1", "15", "0", "0")).contains(ChatManageFlow.Option.NICKNAMES),
                "an encrypted one-to-one takes a nickname");
        ChatManageFlow.Command set = ChatManageFlow.Command.nickname("42", "8", "Sammy", "Sam Sample");
        ChatManageFlow.Command clear = ChatManageFlow.Command.nickname("42", "8", "", "Sam Sample");
        check(ChatManageFlow.NICKNAME == 13 && set.action == 13 && set.thread.equals("42")
                && set.ids.length == 1 && set.ids[0].equals("8") && set.name.equals("Sammy"), "the native fields");
        check(set.message.contains("Everyone") && set.button.equals("Set")
                && clear.name.isEmpty() && clear.button.equals("Clear"), "says what others see");
        for (ChatManageFlow.Command command : Arrays.asList(set, clear)) {
            Harness off = new Harness();
            off.sending = false;
            off.start(command);
            check(off.questions == 0 && off.sent.isEmpty()
                    && ChatManageFlow.SENDING_OFF.equals(off.last()), "sending off");
            Harness h = new Harness();
            h.start(command);
            check(h.questions == 1 && h.sent.isEmpty(), "asks first");
            h.accept();
            h.yes.run();
            h.start(command);
            h.state = "unknown";
            h.advance(70_000);
            check(h.sent.size() == 1 && h.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.UNKNOWN)),
                    "sent once, an unknown result stays unknown");
        }
    }

    private static void changesForEveryone() {
        ChatManageFlow.Command emoji = ChatManageFlow.Command.quickEmoji("42", "🌻");
        ChatManageFlow.Command theme = ChatManageFlow.Command.theme("42", "900000000000001");
        ChatManageFlow.Command photo = ChatManageFlow.Command.photo("42", new byte[]{ 1, 2, 3 });
        check(ChatManageFlow.QUICK_EMOJI == 14 && ChatManageFlow.PHOTO == 15 && ChatManageFlow.THEME == 16
                && emoji.action == 14 && emoji.name.equals("🌻") && theme.action == 16
                && theme.ids.length == 1 && theme.ids[0].equals("900000000000001")
                && photo.action == 15 && photo.photo.length == 3 && emoji.photo == null, "the native fields");
        check(theme.title == null, "a theme was seen in a preview, and asks nothing");
        check(emoji.message.contains("Everyone") && photo.message.contains("Everyone") && photo.message.contains("without end-to-end"),
                "each says who sees it");
        ChatManageFlow.Command pin = ChatManageFlow.Command.pin("42", "mid.1", true);
        ChatManageFlow.Command unpin = ChatManageFlow.Command.pin("42", "mid.1", false);
        check(pin.action == 17 && unpin.action == 18 && pin.name.equals("mid.1") && unpin.name.equals("mid.1")
                && pin.ids.length == 0 && pin.title != null && unpin.title != null
                && pin.message.startsWith("Everyone in the chat can see pinned messages")
                && pin.button.equals("Pin") && unpin.button.equals("Unpin"), "what a pin sends and asks");
        for (ChatManageFlow.Command command : Arrays.asList(emoji, photo, pin, unpin)) {
            Harness off = new Harness();
            off.sending = false;
            check(!off.flow.offer() && ChatManageFlow.SENDING_OFF.equals(off.last()), "no picker when off");
            off.start(command);
            check(off.questions == 0 && off.sent.isEmpty(), "sending off");

            Harness flipped = new Harness();
            check(flipped.flow.offer(), "a picker when on");
            flipped.start(command);
            flipped.sending = false;
            flipped.yes.run();
            check(flipped.sent.isEmpty() && ChatManageFlow.SENDING_OFF.equals(flipped.last()), "off while asking");

            Harness h = new Harness();
            h.start(command);
            check(h.questions == 1 && h.sent.isEmpty(), "asks before anything is sent or uploaded");
            h.accept();
            h.yes.run();
            h.start(command);
            check(!h.flow.offer() && h.sent.size() == 1, "one at a time");
            h.state = "queued";
            h.advance(130_000);
            check(h.sent.size() == 1 && h.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.UNKNOWN)),
                    "sent once, unanswered is unknown");
        }
        Harness seen = new Harness();
        seen.start(theme);
        check(seen.questions == 0 && seen.sent.size() == 1, "the theme goes out as it was chosen");
        // A photo is given time for the upload before the task.
        Harness h = new Harness();
        h.start(photo);
        h.accept();
        h.state = "queued";
        h.advance(90_000);
        check(h.outcomes.isEmpty(), "still uploading");
        h.state = "failed";
        h.advance(ChatManageFlow.POLL_MS);
        check(h.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.FAILED)), "a refused task is a failure");
    }

    private static void photoShapes() {
        // Behind a chat a photo stays whole, and is decoded no smaller than it is kept.
        check(ChatPhoto.sample(1000, 2000) == 1 && ChatPhoto.sample(8160, 6120) == 2 && ChatPhoto.sample(12240, 16320) == 4
                && ChatPhoto.sample(0, 5) == 0 && ChatPhoto.sample(40000, 5) == 0, "a photo behind a chat");
        check(GroupPhoto.sampleSize(800, 600) == 1 && GroupPhoto.sampleSize(4000, 3000) == 2
                && GroupPhoto.sampleSize(8000, 6000) == 4, "decoded near the size needed");
        for (int[] size : new int[][]{ { 32768, 32768 }, { 32768, 1000 }, { 500, 32768 }, { 12000, 12000 } }) {
            int sample = GroupPhoto.sampleSize(size[0], size[1]);
            check(sample > 0 && (long) (size[0] / sample) * (size[1] / sample) <= GroupPhoto.MAX_PIXELS,
                    "bounded decode");
        }
        for (int[] bad : new int[][]{ { 0, 10 }, { 10, -1 }, { 32769, 10 } })
            check(GroupPhoto.sampleSize(bad[0], bad[1]) == 0, "refused unread");
        check(Arrays.equals(GroupPhoto.square(400, 300), new int[]{ 50, 0, 300 })
                && Arrays.equals(GroupPhoto.square(300, 401), new int[]{ 0, 50, 300 }), "the centre square");
    }

    /** A plain group as saved: account 7 and person 8, in the given folder. */
    private static ChatManageFlow.Chat group(String folder, String member, String ownAdmin, String theirAdmin) {
        return ChatManageFlow.Chat.parse(new String[]{ "0", "2", member, "1", "Synthetic", "0", folder, "", "0",
                ownAdmin, "", "", "0", "13 14 16 19 20", "0", "7", "Me", "", ownAdmin, "8", "Sam Sample", "", theirAdmin });
    }

    /** Every saved shape of a chat, as the session hands it over. */
    private static List<ChatManageFlow.Chat> shapes() {
        List<ChatManageFlow.Chat> all = new java.util.ArrayList<>();
        for (String encrypted : new String[]{ "0", "1" })
        for (String kind : new String[]{ "1", "2", "3", "15", "16" })
        for (String member : new String[]{ "0", "1" })
        for (String listed : new String[]{ "0", "1" })
        for (String folder : new String[]{ "0", "1", "2", "3", "4" })
        for (String blocked : new String[]{ "0", "1" })
            all.add(ChatManageFlow.Chat.parse(new String[]{ encrypted, kind, member, listed, "Synthetic", "0",
                    folder, "8", blocked, "1", "", "", "0", "13 14 16 19 20", "0", "7", "", "", "1", "8", "Sam Sample", "", "0" }));
        return all;
    }

    private static void archiveIsNeverADelete() {
        check(ChatManageFlow.ARCHIVE == 19 && ChatManageFlow.UNARCHIVE == 20 && ChatManageFlow.DELETE == 5
                && ChatManageFlow.MARK_UNREAD == 21 && ChatManageFlow.MAKE_ADMIN == 22
                && ChatManageFlow.REMOVE_ADMIN == 23, "the native numbers");
        check(ChatManageFlow.Command.archive("42").action == ChatManageFlow.ARCHIVE
                && ChatManageFlow.Command.unarchive("42").action == ChatManageFlow.UNARCHIVE, "their own actions");
        for (ChatManageFlow.Chat chat : shapes()) {
            for (ChatManageFlow.Option option : ChatManageFlow.Option.values()) {
                ChatManageFlow.Command command = ChatManageFlow.Command.chosen(option, "42", chat);
                check((command != null && command.action == ChatManageFlow.DELETE)
                        == (option == ChatManageFlow.Option.DELETE && !chat.encrypted),
                        "only the delete option deletes: " + option);
                if (option == ChatManageFlow.Option.ARCHIVE)
                    check(command != null && command.action == ChatManageFlow.ARCHIVE, "archive archives");
                if (option == ChatManageFlow.Option.UNARCHIVE)
                    check(command != null && command.action == ChatManageFlow.UNARCHIVE, "unarchive unarchives");
            }
        }
        for (ChatManageFlow.Option typed : new ChatManageFlow.Option[]{ ChatManageFlow.Option.MEMBERS,
                ChatManageFlow.Option.RENAME, ChatManageFlow.Option.PHOTO, ChatManageFlow.Option.NICKNAMES,
                ChatManageFlow.Option.QUICK_EMOJI, ChatManageFlow.Option.THEME, ChatManageFlow.Option.MUTE })
            check(ChatManageFlow.Command.chosen(typed, "42", group("0", "1", "0", "0")) == null,
                    "nothing is sent for what needs a screen first: " + typed);

        ChatManageFlow.Command archive = ChatManageFlow.Command.archive("42");
        ChatManageFlow.Command delete = ChatManageFlow.Command.delete("42", true, true);
        check(archive.button.equals("Archive") && delete.button.equals("Delete")
                && !archive.title.equals(delete.title) && !archive.message.equals(delete.message)
                && archive.message.contains("does not delete"), "each asks its own question");

        // The question answered yes sends the archive and only the archive, once.
        Harness h = new Harness();
        h.start(archive);
        check(h.questions == 1 && h.sent.isEmpty(), "archive asks first");
        h.accept();
        h.yes.run();
        h.start(delete);
        check(h.sent.size() == 1 && h.sent.get(0).action == ChatManageFlow.ARCHIVE && h.questions == 1,
                "one archive, and nothing else while it is out");
        h.state = "unknown";
        h.advance(70_000);
        check(h.sent.size() == 1 && h.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.UNKNOWN)),
                "a lost answer is unknown and nothing is sent after it");

        Harness back = new Harness();
        back.start(ChatManageFlow.Command.unarchive("42"));
        check(back.questions == 0 && back.sent.size() == 1, "bringing a chat back needs no question");
        back.pending.accept(1);
        back.advance(70_000);
        check(back.sent.size() == 1 && back.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.UNKNOWN)),
                "nor is it repeated");

        Harness gone = new Harness();
        gone.start(archive);
        gone.accept();
        gone.state = "gone";
        gone.advance(ChatManageFlow.POLL_MS);
        check(gone.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.GONE)) && gone.sent.size() == 1,
                "a chat that went is not called archived");
        check(ChatManageFlow.text(archive, ChatManageFlow.Outcome.GONE).contains("cannot be told")
                && ChatManageFlow.text(archive, ChatManageFlow.Outcome.UNKNOWN).contains("cannot be told")
                && ChatManageFlow.text(archive, ChatManageFlow.Outcome.UNKNOWN).contains("will not be sent again")
                && !ChatManageFlow.text(archive, ChatManageFlow.Outcome.UNKNOWN).equals(
                        ChatManageFlow.text(delete, ChatManageFlow.Outcome.UNKNOWN))
                && ChatManageFlow.text(delete, ChatManageFlow.Outcome.UNKNOWN).equals(ChatManageFlow.UNKNOWN),
                "what cannot be told is said");
    }

    private static void unreadOnTheAccount() {
        ChatManageFlow.Chat plain = group("0", "1", "0", "0");
        Harness h = new Harness();
        h.flow.markUnread("42", plain);
        check(h.questions == 0 && h.sent.size() == 1 && h.sent.get(0).action == ChatManageFlow.MARK_UNREAD,
                "one request for one press, no question");
        h.pending.accept(1);
        h.advance(70_000);
        check(h.sent.size() == 1, "not repeated");

        Harness off = new Harness();
        off.sending = false;
        off.flow.markUnread("42", plain);
        check(off.sent.isEmpty() && ChatManageFlow.UNREAD_SENDING_OFF.equals(off.last()), "switch off");
        Harness offline = new Harness();
        offline.online = false;
        offline.flow.markUnread("42", plain);
        check(offline.sent.isEmpty() && ChatManageFlow.UNREAD_OFFLINE.equals(offline.last()), "offline");
        Harness sealed = new Harness();
        sealed.flow.markUnread("42", direct("1", "15", "0", "0"));
        check(sealed.sent.size() == 1 && sealed.sent.get(0).action == ChatManageFlow.MARK_UNREAD,
                "an encrypted chat is marked on the account too");
        for (String encrypted : new String[]{ "0", "1" }) {
            Harness kept = new Harness();
            kept.flow.markUnread("42", restricted(encrypted, encrypted.equals("0") ? "1" : "15", "0", "0", "1"));
            check(kept.sent.isEmpty() && ChatManageFlow.UNREAD_RESTRICTED.equals(kept.last()),
                    "nothing is sent for a restricted person's chat");
        }
        for (String said : new String[]{ ChatManageFlow.UNREAD_SENDING_OFF, ChatManageFlow.UNREAD_OFFLINE,
                ChatManageFlow.UNREAD_RESTRICTED, ChatManageFlow.UNREAD_REFUSED })
            check(said.contains("on this device only"), "says the mark is here only");
        Harness held = new Harness();
        held.flow.markUnread("42", direct("0", "1", "1", "0"));
        held.flow.markUnread("42", null);
        held.flow.markUnread("42", ChatManageFlow.Chat.parse(new String[]{ "0", "0", "0", "0", "", "0", "", "",
                "0", "0" , "", "", "0", "13 14 16 19 20", "0"}));
        check(held.sent.isEmpty() && held.statuses.isEmpty(), "a request or an unsaved chat sends nothing");
    }

    private static ChatManageFlow.Chat approving(String approval, String admin) {
        return ChatManageFlow.Chat.parse(new String[]{ "0", "2", "1", "1", "Synthetic", "0", "0", "", "0",
                admin, "", approval, "0", "13 14 16 19 20", "0", "7", "Me", "", admin });
    }

    private static void approvalIsAskedFirstAndNeverSentTwice() {
        check(ChatManageFlow.options(approving("0", "1")).contains(ChatManageFlow.Option.APPROVAL)
                && ChatManageFlow.options(approving("1", "1")).contains(ChatManageFlow.Option.APPROVAL),
                "offered to an admin");
        check(!ChatManageFlow.options(approving("0", "0")).contains(ChatManageFlow.Option.APPROVAL)
                && !ChatManageFlow.options(approving("", "1")).contains(ChatManageFlow.Option.APPROVAL),
                "not without the right or the setting");
        ChatManageFlow.Command on = ChatManageFlow.Command.approval("42", true);
        ChatManageFlow.Command off = ChatManageFlow.Command.approval("42", false);
        check(on.action == 24 && off.action == 25 && on.ids.length == 0, "the native numbers");
        for (ChatManageFlow.Command command : Arrays.asList(on, off)) {
            Harness h = new Harness();
            h.start(command);
            check(h.questions == 1 && h.sent.isEmpty() && command.message.contains("Everyone"), "asks first");
            h.no.run();
            h.yes.run();
            check(h.sent.isEmpty(), "cancel changes nothing");
            h.start(command);
            h.accept();
            h.state = "unknown";
            h.advance(ChatManageFlow.POLL_MS);
            h.advance(ChatManageFlow.TIMEOUT_MS);
            check(h.sent.size() == 1 && h.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.UNKNOWN)),
                    "an unknown result is said and not sent again");
        }
        check(ChatManageFlow.staleApproval(approving("0", "1"), false) == null
                && ChatManageFlow.staleApproval(approving("1", "1"), true) == null, "a current setting");
        for (String stale : new String[]{
                ChatManageFlow.staleApproval(approving("1", "1"), false),
                ChatManageFlow.staleApproval(approving("", "1"), false),
                ChatManageFlow.staleApproval(approving("0", "0"), false),
                ChatManageFlow.staleApproval(approving("0", "1"), null),
                ChatManageFlow.staleApproval(null, false)})
            check(ChatManageFlow.SETTING_STALE.equals(stale), "changed since it was drawn");
    }

    private static ChatManageFlow.Chat linked(String kind, String encrypted, String admin, String link) {
        return ChatManageFlow.Chat.parse(new String[]{ encrypted, kind, "1", "1", "Synthetic", "0", "0", "", "0",
                admin, link, "0", "0", "13 14 16 19 20", "0", "7", "Me", "", admin });
    }

    private static void resettingTheInviteLinkIsAskedFirstAndNeverSentTwice() {
        String link = "https://example.org/j/abc";
        List<ChatManageFlow.Option> offered = ChatManageFlow.options(linked("2", "0", "1", link));
        check(offered.contains(ChatManageFlow.Option.RESET_INVITE), "offered to an admin of a plain group with a link");
        for (ChatManageFlow.Chat without : new ChatManageFlow.Chat[]{ linked("2", "0", "0", link),
                linked("2", "0", "1", ""), linked("1", "0", "1", link), linked("16", "1", "1", link),
                linked("15", "1", "1", link) })
            check(!ChatManageFlow.options(without).contains(ChatManageFlow.Option.RESET_INVITE),
                    "not without the right, a link, a group, or a plain chat");
        ChatManageFlow.Command reset = ChatManageFlow.Command.resetInvite("42");
        check(reset.action == 31 && reset.action == ChatManageFlow.RESET_INVITE && reset.ids.length == 0
                && reset.name.isEmpty() && reset.thread.equals("42"), "the native number and nothing else");
        check("Reset invite link?".equals(reset.title) && "Reset".equals(reset.button)
                && ("The current link will stop working. People who already joined stay in the group.")
                        .equals(reset.message), "the question");
        Harness h = new Harness();
        h.start(reset);
        check(h.questions == 1 && h.sent.isEmpty(), "asks first");
        h.no.run();
        h.yes.run();
        check(h.sent.isEmpty(), "cancel changes nothing");
        h.start(reset);
        h.accept();
        check(h.sent.size() == 1 && h.sent.get(0).action == ChatManageFlow.RESET_INVITE, "one request");
        h.state = "unknown";
        h.advance(ChatManageFlow.POLL_MS);
        h.advance(ChatManageFlow.TIMEOUT_MS);
        check(h.sent.size() == 1 && h.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.UNKNOWN)),
                "an unknown result is said and not sent again");
        for (boolean sending : new boolean[]{ false, true }) {
            Harness gate = new Harness();
            gate.sending = sending;
            gate.start(reset);
            check(gate.sent.isEmpty() && gate.questions == (sending ? 1 : 0)
                    && (sending || ChatManageFlow.SENDING_OFF.equals(gate.last())), "nothing is asked or sent with sending off");
        }
        Harness offline = new Harness();
        offline.online = false;
        offline.start(reset);
        check(offline.sent.isEmpty() && ChatManageFlow.OFFLINE.equals(offline.last()), "nothing is sent offline");
        for (ChatManageFlow.Outcome ended : new ChatManageFlow.Outcome[]{ ChatManageFlow.Outcome.FAILED,
                ChatManageFlow.Outcome.UNKNOWN })
            check(ChatManageFlow.text(reset, ended).equals(ChatManageFlow.text(ended)), "said as any other change");

        check(ChatManageFlow.staleInvite(linked("2", "0", "1", link), link) == null, "a current link");
        for (String stale : new String[]{
                ChatManageFlow.staleInvite(linked("2", "0", "1", "https://example.org/j/new"), link),
                ChatManageFlow.staleInvite(linked("2", "0", "1", ""), link),
                ChatManageFlow.staleInvite(linked("2", "0", "0", link), link),
                ChatManageFlow.staleInvite(linked("16", "1", "1", link), link),
                ChatManageFlow.staleInvite(linked("2", "0", "1", link), null),
                ChatManageFlow.staleInvite(linked("2", "0", "1", link), ""),
                ChatManageFlow.staleInvite(null, link)})
            check(ChatManageFlow.SETTING_STALE.equals(stale), "changed since it was drawn");
    }

    private static void adminsAreAskedForByName() {
        ChatManageFlow.Chat mine = group("0", "1", "1", "0");
        check(mine.admin && mine.runsGroup() && !mine.member("8").admin && mine.member("7").admin, "who runs it");
        ChatManageFlow.Command make = ChatManageFlow.Command.admin("42", "8", "Sam Sample", true);
        ChatManageFlow.Command drop = ChatManageFlow.Command.admin("42", "8", "Sam Sample", false);
        check(make.action == ChatManageFlow.MAKE_ADMIN && drop.action == ChatManageFlow.REMOVE_ADMIN
                && make.ids.length == 1 && make.ids[0].equals("8"), "the native fields");
        for (ChatManageFlow.Command command : Arrays.asList(make, drop)) {
            check(command.title.contains("Sam Sample") && command.message.contains("Sam Sample")
                    && command.message.contains("Everyone"), "names the person and who sees it");
            Harness h = new Harness();
            h.start(command);
            check(h.questions == 1 && h.sent.isEmpty(), "asks first");
            h.no.run();
            check(h.sent.isEmpty(), "cancel changes no one");
        }
        check(make.message.contains("remov") && !make.title.equals(drop.title), "says what it gives");

        check(ChatManageFlow.staleRole(mine, "8", false) == null
                && ChatManageFlow.staleRole(group("0", "1", "1", "1"), "8", true) == null, "a current list");
        check(ChatManageFlow.LIST_STALE.equals(ChatManageFlow.staleRole(mine, "8", true))
                && ChatManageFlow.LIST_STALE.equals(ChatManageFlow.staleRole(mine, "9", false))
                && ChatManageFlow.LIST_STALE.equals(ChatManageFlow.staleRole(group("0", "1", "0", "0"), "8", false))
                && ChatManageFlow.LIST_STALE.equals(ChatManageFlow.staleRole(group("0", "0", "1", "0"), "8", false))
                && ChatManageFlow.LIST_STALE.equals(ChatManageFlow.staleRole(null, "8", false)),
                "a changed role, a person who left, or an account that no longer runs the group");

        ChatManageFlow.Member sam = new ChatManageFlow.Member("8", "Sam Sample", "", true);
        ChatManageFlow.Member nicked = new ChatManageFlow.Member("8", "Sam Sample", "Sammy", true);
        check("Admin".equals(ChatManageFlow.underName(sam, "7", true))
                && "Sam Sample \u00B7 Admin".equals(ChatManageFlow.underName(nicked, "7", true))
                && "Sam Sample".equals(ChatManageFlow.underName(nicked, "7", false))
                && "".equals(ChatManageFlow.underName(new ChatManageFlow.Member("8", "Sam", ""), "7", true)),
                "who is an admin, in a plain group only");
    }

    private static void disappearingIsAskedOnceAndNeverSentTwice() {
        ChatManageFlow.Command on = ChatManageFlow.Command.disappearing("42", 86_400);
        check(on.action == ChatManageFlow.DISAPPEARING && "42".equals(on.thread) && "86400".equals(on.name)
                && "Turn on disappearing messages?".equals(on.title) && "Turn on".equals(on.button)
                && "New messages will disappear for everyone in the chat 24 hours after they\u2019ve been sent."
                        .equals(on.message), "says who is affected: " + on.message);
        ChatManageFlow.Command off = ChatManageFlow.Command.disappearing("42", 0);
        check("0".equals(off.name) && "Turn off disappearing messages?".equals(off.title)
                && "Turn off".equals(off.button) && off.message.contains("everyone in the chat"), "off");
        Harness h = new Harness();
        h.sending = false;
        h.start(on);
        check(h.questions == 0 && h.sent.isEmpty() && ChatManageFlow.SENDING_OFF.equals(h.last()), "sending off");
        h.sending = true;
        h.online = false;
        h.start(on);
        check(h.questions == 0 && h.sent.isEmpty() && ChatManageFlow.OFFLINE.equals(h.last()), "offline");
        h.online = true;
        h.start(on);
        h.no.run();
        h.yes.run();
        check(h.questions == 1 && h.sent.isEmpty(), "cancel sends nothing");
        h.start(on);
        h.accept();
        h.yes.run();
        check(h.questions == 2 && h.sent.size() == 1, "one question, one send");
        h.advance(61_000);
        check(h.outcomes.equals(Arrays.asList(ChatManageFlow.Outcome.UNKNOWN)) && h.sent.size() == 1,
                "no repeat on timeout");
        check(ChatManageFlow.text(on, ChatManageFlow.Outcome.UNKNOWN).contains("will not be sent again"),
                "and says so");
    }

    public static void main(String[] args) {
        disappearingIsAskedOnceAndNeverSentTwice();
        archiveIsNeverADelete();
        unreadOnTheAccount();
        adminsAreAskedForByName();
        approvalIsAskedFirstAndNeverSentTwice();
        resettingTheInviteLinkIsAskedFirstAndNeverSentTwice();
        changesForEveryone();
        photoShapes();
        nicknames();
        sealedSettings();
        contactCardsAndUnblocking();
        restrictions();
        messageRemoval();
        encryptedDeletion();
        whatIsOffered();
        heldChatsOfferOnlyAcceptDeleteAndBlock();
        acceptAndBlock();
        eachAsksFirstAndSaysWhatOthersSee();
        sendingOffOrOfflineSendsNothing();
        doubleTapsSendOnce();
        outcomes();
        someNotAdded();
        newGroupOpensOnceSaved();
        System.out.println("ChatManageFlowTest ok (" + checks + " checks)");
    }
}
