package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.function.Consumer;

/** "New message": debounce, stale answers, dedupe, the sending switch, and creating at most once. */
public final class NewMessageFlowTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static final class Harness implements NewMessageFlow.Port, NewMessageFlow.Timer, NewMessageFlow.Screen {
        private static final class Task {
            final Runnable run;
            final long at;
            Task(Runnable run, long at) { this.run = run; this.at = at; }
        }

        final List<Task> tasks = new ArrayList<>();
        long now;
        boolean online = true, sending = true;
        final List<String> searches = new ArrayList<>(), creates = new ArrayList<>(), opened = new ArrayList<>();
        final List<Consumer<List<NewMessageFlow.Person>>> localReads = new ArrayList<>();
        final List<String[]> results = new ArrayList<>();
        String chat, state = "sent";
        List<NewMessageFlow.Person> saved, more, suggested;
        /** Reads of suggested people: what was asked, and the way to answer. */
        final List<Boolean> suggestedAsked = new ArrayList<>();
        final List<Consumer<List<NewMessageFlow.Person>>> suggestedReads = new ArrayList<>();
        String status;
        boolean busy;
        int questions;
        Runnable yes, no;
        final NewMessageFlow flow;

        Harness() { flow = new NewMessageFlow(this, this, this); }
        Harness(String... excluded) {
            flow = new NewMessageFlow(this, this, this, new java.util.HashSet<>(Arrays.asList(excluded)));
        }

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
        public void savedChats(String query, Consumer<List<NewMessageFlow.Person>> done) { localReads.add(done); }
        public void suggested(boolean groupMembers, Consumer<List<NewMessageFlow.Person>> done) {
            suggestedAsked.add(groupMembers);
            suggestedReads.add(done);
        }
        public long search(String query) {
            searches.add(query);
            results.add(null);
            return searches.size();
        }
        public String[] result(long search) { return results.get((int) search - 1); }
        public void findChat(String user, Consumer<String> done) { done.accept(chat); }
        public long create(long search, String user) {
            creates.add(search + ":" + user);
            return creates.size();
        }
        public String createState(long create) { return state; }

        public void show(List<NewMessageFlow.Person> saved, List<NewMessageFlow.Person> more,
                List<NewMessageFlow.Person> suggested, String status, boolean busy) {
            this.saved = saved;
            this.more = more;
            this.suggested = suggested;
            this.status = status;
            this.busy = busy;
        }
        public void confirm(NewMessageFlow.Person person, Runnable yes, Runnable no) {
            questions++;
            this.yes = yes;
            this.no = no;
        }
        public void open(String thread) { opened.add(thread); }

        /** Type, let the debounce pass, and answer both searches with one new person. */
        NewMessageFlow.Person found() {
            flow.query("sam");
            advance(300);
            localReads.get(localReads.size() - 1).accept(new ArrayList<>());
            results.set(results.size() - 1, new String[]{ "done", "202", "Sam Sample", "", "" });
            advance(200);
            return more.get(0);
        }
    }

    private static NewMessageFlow.Person savedChat(String thread) {
        return new NewMessageFlow.Person(null, "Saved", "", thread);
    }

    private static void debounceAndStaleAnswers() {
        Harness h = new Harness();
        h.flow.start();
        check(NewMessageFlow.HINT.equals(h.status), "hint before typing");
        h.flow.query("s");
        h.advance(200);
        h.flow.query("sa");
        h.advance(299);
        check(h.searches.isEmpty() && h.localReads.isEmpty(), "nothing before the pause");
        h.advance(1);
        check(h.searches.equals(Arrays.asList("sa")), "one search for the settled text");
        check(NewMessageFlow.SEARCHING.equals(h.status), "loading");
        Consumer<List<NewMessageFlow.Person>> oldRead = h.localReads.get(0);
        h.flow.query("sam");
        h.results.set(0, new String[]{ "done", "1", "Old", "", "" });
        oldRead.accept(Arrays.asList(savedChat("9")));
        h.advance(300);
        check(h.saved.isEmpty() && h.more.isEmpty(), "older answers never replace newer ones");
        h.localReads.get(1).accept(new ArrayList<>());
        h.results.set(1, new String[]{ "done" });
        h.advance(200);
        check(NewMessageFlow.NONE.equals(h.status), "empty");
        h.flow.query("  ");
        check(NewMessageFlow.HINT.equals(h.status), "cleared");
        h.flow.close();
        check(h.tasks.isEmpty(), "closing cancels every timer");
    }

    private static void dedupeAndFailures() {
        Harness h = new Harness();
        h.flow.query("sam");
        h.advance(300);
        h.localReads.get(0).accept(Arrays.asList(savedChat("202"), savedChat("900")));
        h.results.set(0, new String[]{ "done",
                "202", "Same id", "", "",
                "203", "Same chat", "", "900",
                "204", "New", "Lives nearby", "" });
        h.advance(200);
        check(h.saved.size() == 2 && h.more.size() == 1 && "204".equals(h.more.get(0).userId), "no duplicates");
        h.flow.pick(h.saved.get(1));
        check(h.opened.equals(Arrays.asList("900")) && h.questions == 0, "a saved chat opens directly");

        Harness failed = new Harness();
        failed.flow.query("sam");
        failed.advance(300);
        failed.advance(10_200);
        check(NewMessageFlow.FAILED.equals(failed.status), "an unanswered search is an error");

        Harness offline = new Harness();
        offline.online = false;
        offline.flow.query("sam");
        offline.advance(300);
        offline.localReads.get(0).accept(Arrays.asList(savedChat("900")));
        check(offline.searches.isEmpty() && offline.saved.size() == 1
                && NewMessageFlow.OFFLINE.equals(offline.status), "offline shows saved chats only");
    }

    private static void sendingOffCreatesNothing() {
        Harness h = new Harness();
        h.sending = false;
        NewMessageFlow.Person person = h.found();
        h.flow.pick(person);
        check(h.questions == 0 && h.creates.isEmpty() && !h.busy, "nothing asked or created");
        check(NewMessageFlow.SENDING_OFF.equals(h.status), "says where the switch is");
        h.chat = "202";
        h.flow.pick(person);
        check(h.opened.equals(Arrays.asList("202")) && h.creates.isEmpty(), "an existing chat still opens");

        Harness flipped = new Harness();
        flipped.flow.pick(flipped.found());
        flipped.sending = false;
        flipped.yes.run();
        check(flipped.creates.isEmpty() && NewMessageFlow.SENDING_OFF.equals(flipped.status),
                "switched off while asking");
    }

    /** Opened from a person's picture: who it was opened for is picked, and nobody else by that name. */
    private static void whoItWasOpenedForIsPicked() {
        Harness h = new Harness();
        h.flow.want("202");
        h.found();
        check(h.questions == 1 && h.creates.isEmpty(), "asked about at once");
        h.yes.run();
        check(h.creates.equals(Arrays.asList("1:202")), "and only then created");

        Harness namesake = new Harness();
        namesake.flow.want("203");
        namesake.found();
        check(namesake.questions == 0 && !namesake.busy, "a namesake is left to choose");

        Harness changed = new Harness();
        changed.flow.want("202");
        changed.flow.query("someone");
        changed.found();
        check(changed.questions == 0, "typing something else ends it");
    }

    private static void createOnceThenOpen() {
        Harness h = new Harness();
        NewMessageFlow.Person person = h.found();
        h.flow.pick(person);
        h.flow.pick(person);
        check(h.questions == 1 && h.busy, "one question at a time");
        h.no.run();
        h.yes.run();
        check(h.creates.isEmpty() && !h.busy, "cancel creates nothing");
        h.flow.pick(person);
        h.yes.run();
        h.yes.run();
        check(h.creates.equals(Arrays.asList("1:202")) && NewMessageFlow.STARTING.equals(h.status), "created once");
        h.flow.query("other");
        h.chat = "202";
        h.advance(500);
        check(h.opened.isEmpty(), "waits while a request is outstanding");
        h.state = "done";
        h.advance(500);
        check(h.opened.equals(Arrays.asList("202")) && h.tasks.isEmpty(), "opens once the chat is saved");
    }

    private static void missingChatAndRejection() {
        Harness h = new Harness();
        NewMessageFlow.Person person = h.found();
        h.flow.pick(person);
        h.yes.run();
        h.state = "unknown";
        h.advance(14_999);
        check(h.busy && NewMessageFlow.STARTING.equals(h.status), "still waiting");
        h.advance(1);
        check(!h.busy && NewMessageFlow.NOT_APPEARED.equals(h.status), "says so after 15 s");
        h.advance(60_000);
        check(h.creates.size() == 1 && h.opened.isEmpty() && h.more.size() == 1, "never resends; list stays");

        Harness rejected = new Harness();
        rejected.flow.pick(rejected.found());
        rejected.yes.run();
        rejected.state = "failed";
        rejected.advance(500);
        check(!rejected.busy && NewMessageFlow.REJECTED.equals(rejected.status), "failed");
    }

    private static void pickingSeveral() {
        Harness h = new Harness("7", "8");
        h.flow.start();
        h.flow.query("sam");
        h.advance(300);
        check(h.localReads.isEmpty(), "saved chats are not people to pick");
        h.results.set(0, new String[]{ "done",
                "7", "Self", "", "", "8", "Member", "", "", "202", "Sam", "", "202", "203", "Alex", "", "" });
        h.advance(200);
        check(h.saved.isEmpty() && h.more.size() == 2, "members and self are left out");
        NewMessageFlow.Person sam = h.more.get(0);
        h.flow.pick(sam);
        check(h.saved.size() == 1 && h.more.size() == 1 && h.opened.isEmpty(), "a saved chat is picked, not opened");
        h.flow.query("alex");
        check(h.saved.size() == 1 && h.more.isEmpty(), "picks survive a new search");
        h.advance(300);
        h.results.set(1, new String[]{ "done", "203", "Alex", "", "" });
        h.advance(200);
        h.flow.pick(h.more.get(0));
        check(h.flow.chosen().size() == 2 && h.questions == 0 && h.creates.isEmpty(), "two picked");
        h.flow.pick(sam);
        check(h.flow.chosen().size() == 1 && "203".equals(h.flow.chosen().get(0).userId), "picking again drops");
        for (int i = 0; i < 60; i++) h.flow.pick(new NewMessageFlow.Person("9" + i, "P", "", null));
        check(h.flow.chosen().size() == NewMessageFlow.MAX_CHOSEN
                && NewMessageFlow.TOO_MANY.equals(h.status), "bounded");

        Harness preset = new Harness("7");
        preset.flow.pick(new NewMessageFlow.Person("201", "Ada", "", null));
        preset.flow.start();
        preset.suggestedReads.get(0).accept(NewMessageFlow.suggestions(new String[]{"201", "Ada", ""}));
        check(preset.saved.size() == 1 && "201".equals(preset.flow.chosen().get(0).userId)
                && preset.suggested.isEmpty() && preset.searches.isEmpty() && preset.creates.isEmpty(),
                "someone picked before the screen opens is shown as picked, and only that");

        Harness offline = new Harness("7");
        offline.online = false;
        offline.flow.query("sam");
        offline.advance(300);
        check(offline.searches.isEmpty() && NewMessageFlow.PICK_OFFLINE.equals(offline.status), "offline");
    }

    private static String names(List<NewMessageFlow.Person> people) {
        StringBuilder out = new StringBuilder();
        for (NewMessageFlow.Person person : people) out.append(person.name).append(' ');
        return out.toString().trim();
    }

    /** People saved on this device are offered before anything is typed, without a request. */
    private static void suggestedBeforeTyping() {
        List<NewMessageFlow.Person> read = NewMessageFlow.suggestions(
                new String[]{"202", "Bo", "e", "201", "Ada", "201", "203", "Cy", ""});
        check("Bo Ada Cy".equals(names(read)), "the order read is the order shown");
        check("e".equals(read.get(0).thread) && "e".equals(read.get(0).picture), "a chat and its picture");
        check(read.get(2).thread == null && "c:203".equals(read.get(2).picture), "a person only in a group");
        check(NewMessageFlow.suggestions(null).isEmpty()
                && NewMessageFlow.suggestions(new String[]{"202", "Bo"}).isEmpty(), "a failed read offers nobody");

        Harness h = new Harness();
        h.flow.start();
        check(h.suggestedAsked.equals(Arrays.asList(false)), "a new message asks for no group people");
        check(NewMessageFlow.HINT.equals(h.status) && h.suggested.isEmpty(), "the hint until they are read");
        h.suggestedReads.get(0).accept(read.subList(0, 2));
        check("Bo Ada".equals(names(h.suggested)) && h.status.isEmpty(), "offered right away");
        h.advance(60_000);
        check(h.searches.isEmpty() && h.localReads.isEmpty() && h.tasks.isEmpty(), "and nothing is asked of the server");
        h.flow.query("z");
        check(h.suggested.isEmpty(), "typing replaces them");
        h.flow.query("");
        check("Bo Ada".equals(names(h.suggested)) && h.suggestedAsked.size() == 1, "and clearing brings them back");
        h.flow.pick(h.suggested.get(1));
        check(h.opened.equals(Arrays.asList("201")) && h.creates.isEmpty() && h.questions == 0, "a tap opens the chat");

        Harness closed = new Harness();
        closed.flow.start();
        closed.flow.close();
        closed.status = null;
        closed.suggestedReads.get(0).accept(read);
        check(closed.status == null, "a late read draws nothing");

        Harness picking = new Harness("7", "202");
        picking.flow.start();
        check(picking.suggestedAsked.equals(Arrays.asList(true)), "picking also offers group people");
        picking.suggestedReads.get(0).accept(read);
        check("Ada Cy".equals(names(picking.suggested)), "members are left out");
        NewMessageFlow.Person cy = picking.suggested.get(1);
        picking.flow.pick(cy);
        check("Cy".equals(names(picking.saved)) && "Ada".equals(names(picking.suggested)), "a pick moves to Selected");
        check(picking.opened.isEmpty() && picking.searches.isEmpty(), "picking asks nothing");
        picking.flow.pick(cy);
        check(picking.saved.isEmpty() && "Ada Cy".equals(names(picking.suggested)), "and moves back");
    }

    public static void main(String[] args) {
        suggestedBeforeTyping();
        pickingSeveral();
        debounceAndStaleAnswers();
        dedupeAndFailures();
        sendingOffCreatesNothing();
        whoItWasOpenedForIsPicked();
        createOnceThenOpen();
        missingChatAndRejection();
        check("SS".equals(NewMessageFlow.initials(" sam middle sample ")), "two initials");
        check("?".equals(NewMessageFlow.initials("  ")), "no name");
        System.out.println("NewMessageFlowTest ok (" + checks + " checks)");
    }
}
