package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.function.LongConsumer;

/** Poll rows, selections, creation checks and the one-command flow. All data is synthetic. */
public final class PollsTest {
    private static final String[] ROW = {"500", "Where to eat?",
            "1", "Ramen", "1", "2", "2", "You", "Sam", "1", "7",
            "2", "Tacos", "0", "0", "0"};

    private static final class Fake implements PollFlow.Port, PollFlow.Screen, NewMessageFlow.Timer {
        boolean online = true, allowed = true;
        String state = "sent";
        long now, answer = 7;
        final List<PollFlow.Command> sent = new ArrayList<>();
        final List<String> said = new ArrayList<>();
        Runnable task, yes, no, onRequest;
        int changes;

        public boolean online() { return online; }
        public boolean sendingAllowed() { return allowed; }
        public void request(PollFlow.Command command, LongConsumer done) {
            sent.add(command);
            done.accept(answer);
        }
        public String state(long request) { return state; }
        public void confirm(PollFlow.Command command, Runnable yes, Runnable no) {
            this.yes = yes;
            this.no = no;
        }
        public void status(String text) { said.add(text); }
        public void changed() { changes++; }
        public long now() { return now; }
        public void post(Runnable next, long delayMs) { task = next; }
        public void cancel(Runnable next) { if (task == next) task = null; }

        void tick(long ms) {
            now += ms;
            Runnable due = task;
            task = null;
            if (due != null) due.run();
        }

        String last() { return said.get(said.size() - 1); }
    }

    private static HashSet<Long> set(Long... ids) { return new HashSet<>(Arrays.asList(ids)); }

    private static String[] without(int count) { return Arrays.copyOf(ROW, ROW.length - count); }

    private static String[] with(int at, String value) {
        String[] out = ROW.clone();
        out[at] = value;
        return out;
    }

    public static void main(String[] args) {
        rows();
        creation();
        voting();
        refusals();
        creating();
        adding();
        System.out.println("PASS polls: rows, selection, creation checks, one command at a time");
    }

    private static void adding() {
        Polls.Poll poll = Polls.parse(ROW);
        assert Polls.optionProblem(poll, " Soup ") == null;
        assert Polls.optionProblem(poll, "  ") != null && Polls.optionProblem(poll, "a\nb") != null;
        assert Polls.optionProblem(poll, " Ramen ") != null : "already listed";
        StringBuilder long100 = new StringBuilder();
        for (int i = 0; i < 100; i++) long100.append('x');
        assert Polls.optionProblem(poll, long100.toString()) == null;
        assert Polls.optionProblem(poll, long100 + "x") != null;
        List<String> most = new ArrayList<>(Arrays.asList("500", "Q?"));
        for (int i = 1; i <= 100; i++) most.addAll(Arrays.asList("" + i, "o" + i, "0", "0", "0"));
        assert Polls.optionProblem(Polls.parse(most.toArray(new String[0])), "Soup") != null : "full";

        Fake fake = new Fake();
        PollFlow flow = new PollFlow(fake, fake, fake);
        int[] queued = {0};
        flow.add("42", poll, "Ramen", () -> queued[0]++);
        assert fake.sent.isEmpty() && queued[0] == 0 && !flow.sending(500);
        fake.allowed = false;
        flow.add("42", poll, "Soup", () -> queued[0]++);
        assert fake.sent.isEmpty() && fake.last().equals(PollFlow.SENDING_OFF);
        fake.allowed = true;

        // A tick that was not sent stays, and the card cannot send twice.
        flow.toggle(poll, 2);
        flow.add("42", poll, " Soup ", () -> queued[0]++);
        flow.add("42", poll, "Soup", () -> queued[0]++);
        assert fake.sent.size() == 1 && queued[0] == 1 && fake.yes == null;
        PollFlow.Command command = fake.sent.get(0);
        assert command.isAdd() && !command.isVote() && command.added.equals("Soup") && command.poll == 500;
        assert flow.sending(500) && !flow.canVote(poll);
        fake.state = "done";
        fake.tick(PollFlow.POLL_MS);
        assert fake.last().equals(PollFlow.ADDED) && flow.note(500) == null;
        assert flow.selection(poll).equals(set(1L, 2L)) && flow.canVote(poll);

        for (String state : new String[]{"failed", "unknown", "absent", "sent"}) {
            fake = new Fake();
            flow = new PollFlow(fake, fake, fake);
            flow.add("42", poll, "Soup", () -> {});
            fake.state = state;
            fake.tick(state.equals("sent") ? PollFlow.TIMEOUT_MS : PollFlow.POLL_MS);
            String expected = state.equals("failed") ? PollFlow.FAILED : PollFlow.NOT_CONFIRMED;
            assert fake.last().equals(expected) && expected.equals(flow.note(500)) : state;
            assert fake.task == null && fake.sent.size() == 1 : "never sent again";
        }
        flow.close();
        flow.add("42", poll, "Soup", () -> {});
        assert fake.sent.size() == 1;
    }

    private static void rows() {
        Polls.Poll poll = Polls.parse(ROW);
        assert poll.id == 500 && poll.title().equals("Where to eat?") && poll.choices.size() == 2;
        assert poll.choices.get(0).mine && poll.choices.get(0).votes == 2 && !poll.choices.get(1).mine;
        assert poll.mine().equals(set(1L)) && poll.people() == 2;
        assert poll.choices.get(0).voters.equals(Arrays.asList("You", "Sam")) && poll.choices.get(0).voterIds.size() == 2;
        assert Polls.parse(with(1, "")).title().equals("Poll");
        String[] many = with(5, "5");
        assert Polls.parse(many).people() == 5 : "more voted than are named";
        assert Polls.parse(null) == null && Polls.parse(new String[0]) == null;
        assert Polls.parse(new String[]{"500", "No options"}) == null;
        for (int cut = 1; cut < 5; cut++) assert Polls.parse(without(cut)) == null : cut;
        assert Polls.parse(with(0, "x")) == null && Polls.parse(with(2, "-1")) == null;
        assert Polls.parse(with(6, "9")) == null && Polls.parse(with(6, "-1")) == null;
        assert Polls.parse(with(1, null)) == null && Polls.parse(with(3, null)) == null;
        assert Polls.count(0).equals("0 votes") && Polls.count(1).equals("1 vote");
        assert Polls.share(0, 0) == 0 && Polls.share(1, 2) == 500 && Polls.share(2, 2) == 1000;
        assert Arrays.equals(Polls.ids(set(5L, 2L)), new long[]{2, 5});
    }

    private static void creation() {
        assert Polls.problem(" Q? ", Arrays.asList("a", "", " b ")) == null;
        assert Polls.filled(Arrays.asList("a", " ", " b\u00a0")).equals(Arrays.asList("a", "b"));
        assert Polls.problem("  ", Arrays.asList("a", "b")) != null;
        assert Polls.problem("Q?", Arrays.asList("a", " ")) != null;
        assert Polls.problem("Q?", Arrays.asList("a", "a ")) != null;
        assert Polls.problem("Q\n?", Arrays.asList("a", "b")) != null;
        assert Polls.problem("Q?", Arrays.asList("a", "b\tc")) != null;
        String smile = new String(Character.toChars(0x1F642));
        StringBuilder long200 = new StringBuilder(), long100 = new StringBuilder();
        for (int i = 0; i < 200; i++) long200.append(smile);
        for (int i = 0; i < 100; i++) long100.append(smile);
        assert Polls.problem(long200.toString(), Arrays.asList(long100.toString(), "b")) == null;
        assert Polls.problem(long200 + "x", Arrays.asList("a", "b")) != null;
        assert Polls.problem("Q?", Arrays.asList(long100 + "x", "b")) != null;
        List<String> options = new ArrayList<>();
        for (int i = 0; i < 100; i++) options.add("option " + i);
        assert Polls.problem("Q?", options) == null;
        options.add("one more");
        assert Polls.problem("Q?", options) != null;
        PollFlow.Command command = PollFlow.Command.create("42", " Q? ", Arrays.asList(" a", "", "b "));
        assert command.question.equals("Q?") && Arrays.equals(command.options, new String[]{"a", "b"});
        assert !command.isVote();
    }

    private static void voting() {
        Polls.Poll poll = Polls.parse(ROW);
        Fake fake = new Fake();
        PollFlow flow = new PollFlow(fake, fake, fake);
        assert flow.selection(poll).equals(set(1L)) && !flow.canVote(poll);
        flow.vote("42", poll);
        assert fake.sent.isEmpty() : "nothing changed, nothing is sent";

        flow.toggle(poll, 2);
        assert flow.selection(poll).equals(set(1L, 2L)) && flow.canVote(poll);
        flow.toggle(poll, 2);
        assert !flow.canVote(poll) : "back to the server's choices";
        flow.toggle(poll, 1);
        assert flow.selection(poll).isEmpty() && flow.canVote(poll) : "taking every vote back";
        flow.toggle(poll, 2);
        assert fake.sent.isEmpty() : "ticking sends nothing";

        flow.vote("42", poll);
        assert fake.sent.size() == 1 && fake.yes == null : "the press is the consent";
        PollFlow.Command command = fake.sent.get(0);
        assert command.thread.equals("42") && command.poll == 500 && Arrays.equals(command.selected, new long[]{2});
        assert flow.sending(500) && !flow.canVote(poll);
        // The card keeps showing the server's state, and the ticks cannot move while sending.
        assert poll.choices.get(0).mine;
        flow.toggle(poll, 1);
        flow.vote("42", poll);
        assert flow.selection(poll).equals(set(2L)) && fake.sent.size() == 1;
        assert !flow.offer() && fake.last().equals(PollFlow.BUSY);
        fake.tick(PollFlow.POLL_MS);
        assert flow.sending(500);
        fake.state = "done";
        fake.tick(PollFlow.POLL_MS);
        assert !flow.sending(500) && fake.last().equals(PollFlow.VOTED) && flow.note(500) == null;
        assert flow.selection(poll).equals(set(1L)) : "what the server's rows say, not what was asked";

        for (String state : new String[]{"failed", "unknown", "absent", "sent"}) {
            fake = new Fake();
            flow = new PollFlow(fake, fake, fake);
            flow.toggle(poll, 2);
            flow.vote("42", poll);
            fake.state = state;
            fake.tick(state.equals("sent") ? PollFlow.TIMEOUT_MS : PollFlow.POLL_MS);
            String expected = state.equals("failed") ? PollFlow.FAILED : PollFlow.UNKNOWN;
            assert fake.last().equals(expected) && expected.equals(flow.note(500)) : state;
            assert fake.task == null && fake.sent.size() == 1 : "never sent again";
            assert flow.selection(poll).equals(set(1L, 2L)) : "the ticks stay for the person";
        }
        flow.toggle(poll, 2);
        assert flow.note(500) == null;
    }

    private static void refusals() {
        Polls.Poll poll = Polls.parse(ROW);
        Fake fake = new Fake();
        PollFlow flow = new PollFlow(fake, fake, fake);
        flow.toggle(poll, 2);
        fake.allowed = false;
        flow.vote("42", poll);
        assert fake.sent.isEmpty() && fake.last().equals(PollFlow.SENDING_OFF) && !flow.sending(500);
        assert !flow.offer();
        fake.allowed = true;
        fake.online = false;
        flow.vote("42", poll);
        assert fake.sent.isEmpty() && fake.last().equals(PollFlow.OFFLINE);
        fake.online = true;
        fake.answer = 0;
        flow.vote("42", poll);
        assert fake.sent.size() == 1 && fake.last().equals(PollFlow.REFUSED) && !flow.sending(500);
        assert PollFlow.REFUSED.equals(flow.note(500)) && fake.task == null;
        flow.close();
        flow.vote("42", poll);
        assert fake.sent.size() == 1;
    }

    private static void creating() {
        PollFlow.Command command = PollFlow.Command.create("42", "Q?", Arrays.asList("a", "b"));
        Fake fake = new Fake();
        PollFlow flow = new PollFlow(fake, fake, fake);
        int[] queued = {0};
        flow.create(command, () -> queued[0]++);
        assert fake.sent.isEmpty() && fake.yes != null : "asked first";
        fake.no.run();
        fake.yes.run();
        assert fake.sent.isEmpty() && flow.offer();

        flow.create(command, () -> queued[0]++);
        // Sending switched off while the question was open.
        fake.allowed = false;
        fake.yes.run();
        assert fake.sent.isEmpty() && fake.last().equals(PollFlow.SENDING_OFF) && queued[0] == 0;
        fake.allowed = true;

        flow.create(command, () -> queued[0]++);
        fake.yes.run();
        fake.yes.run();
        fake.no.run();
        assert fake.sent.size() == 1 && queued[0] == 1;
        fake.state = "done";
        fake.tick(PollFlow.POLL_MS);
        assert fake.last().equals(PollFlow.CREATED) && flow.offer();

        flow.create(command, () -> queued[0]++);
        flow.close();
        fake.yes.run();
        assert fake.sent.size() == 1 : "a closed screen sends nothing";
    }
}
