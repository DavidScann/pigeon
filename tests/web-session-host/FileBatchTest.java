package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;

/** Several files with one press: each sent once, in order, one at a time, and a truthful account at any end. */
public final class FileBatchTest {
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    private static final class Fake implements FileBatch.Chat, FileBatch.Files {
        boolean open = true, ready = true, live = true, accept = true;
        final List<String> sent = new ArrayList<>();
        final List<Integer> asked = new ArrayList<>();
        final List<Consumer<NativeSendFlow.File>> waiting = new ArrayList<>();
        final List<NativeSendFlow.File> made = new ArrayList<>();
        final Map<Long, NativeSendFlow.Outcome> outcomes = new HashMap<>();
        int ended;

        public boolean open() { return open; }
        public boolean ready() { return ready; }
        public boolean live() { return live; }
        public NativeSendFlow.Outcome outcome(long request) { return outcomes.get(request); }
        boolean large;
        public long send(NativeSendFlow.File file) {
            check(large ? file.large.head(1).length == 1 : file.bytes[0] == 7, "the bytes are whole when handed over");
            sent.add(file.name + (file.caption.isEmpty() ? "" : " " + file.caption));
            return accept ? sent.size() : 0;
        }
        public void prepare(int index, Consumer<NativeSendFlow.File> done) {
            asked.add(index);
            waiting.add(done);
        }
        /** Answers the newest ask with a file, as the worker would. */
        NativeSendFlow.File answer() {
            NativeSendFlow.File file = new NativeSendFlow.File("f" + asked.get(asked.size() - 1), "image/jpeg",
                    new byte[] {7}, false, 1, 1, new byte[] {7});
            made.add(file);
            waiting.remove(waiting.size() - 1).accept(file);
            return file;
        }
        void end(long request, String state) { outcomes.put(request, new NativeSendFlow.Outcome(state, "upload_failed", 0)); }
        FileBatch batch(int count, String caption, int captioned) {
            return new FileBatch(this, this, count, caption, captioned, () -> ended++);
        }
        boolean wiped() {
            for (NativeSendFlow.File file : made) if (file.bytes[0] != 0 || file.thumbnail[0] != 0) return false;
            return true;
        }
    }

    private static final List<String> NAMES = Arrays.asList("a.jpg", "b.jpg", "c.jpg", "d.jpg");

    public static void main(String[] args) {
        allSent();
        oneFailsAlone();
        large();
        halted();
        chatClosed();
        stopped();
        refusedAtTheDoor();
        System.out.println("FileBatchTest: " + assertions + " assertions passed");
    }

    private static void allSent() {
        Fake fake = new Fake();
        FileBatch batch = fake.batch(3, "words", 1);
        batch.step();
        batch.step();
        check(fake.asked.equals(Arrays.asList(0)) && fake.sent.isEmpty(), "one file is prepared, once");
        Consumer<NativeSendFlow.File> first = fake.waiting.get(0);
        NativeSendFlow.File file = fake.answer();
        first.accept(file);
        check(fake.sent.equals(Arrays.asList("f0")) && fake.wiped(), "handed over once, then wiped");
        batch.step();
        fake.outcomes.put(1L, new NativeSendFlow.Outcome("sending", null, 0));
        batch.step();
        check(fake.asked.size() == 1 && fake.sent.size() == 1, "nothing more while it is on its way");
        fake.end(1, "confirmed");
        batch.step();
        check(fake.asked.equals(Arrays.asList(0, 1)), "the next is read after the confirmation");
        fake.ready = false;
        fake.answer();
        batch.step();
        check(fake.sent.size() == 1, "waits while the chat is busy with something else");
        fake.ready = true;
        batch.step();
        check(fake.sent.equals(Arrays.asList("f0", "f1 words")), "the caption goes with the file it was given to");
        fake.end(2, "confirmed");
        batch.step();
        fake.answer();
        fake.end(3, "confirmed");
        batch.step();
        batch.step();
        batch.stop();
        check(batch.done() && fake.ended == 1 && fake.sent.equals(Arrays.asList("f0", "f1 words", "f2")),
                "each once, in order");
        check(batch.brief() == null && batch.report(NAMES) == null && fake.wiped(), "nothing to tell");
    }

    private static void oneFailsAlone() {
        for (String state : new String[] {"rejected", "not_sent", "unconfirmed"}) {
            Fake fake = new Fake();
            FileBatch batch = fake.batch(4, "", 0);
            batch.step();
            fake.answer();
            fake.end(1, "confirmed");
            batch.step();
            fake.answer();
            fake.end(2, state);
            batch.step();
            check(!batch.done() && fake.asked.equals(Arrays.asList(0, 1, 2)) && batch.index() == 2,
                    state + ": the next one still goes");
            fake.answer();
            check(batch.request() == 3, "and is on its way");
            fake.end(3, "confirmed");
            batch.step();
            fake.answer();
            fake.end(4, "confirmed");
            batch.step();
            batch.step();
            check(batch.done() && fake.ended == 1 && fake.wiped()
                    && fake.sent.equals(Arrays.asList("f0", "f1", "f2", "f3")), state + ": each once, none again");
            String report = batch.report(NAMES);
            check(report.startsWith("Sent 3 of 4 files.") && report.contains("\n\nSent:\na.jpg\nc.jpg\nd.jpg"),
                    report);
            if (state.equals("unconfirmed")) {
                check(report.contains("check your phone:\nb.jpg") && !report.contains("Not sent:"), report);
                check(batch.brief().equals("Sent 3 of 4 files. 1 is not confirmed: check your phone."), batch.brief());
            } else {
                check(report.contains("Not sent:\nb.jpg \u2014 Not delivered") && !report.contains("check your phone:"),
                        report);
                check(batch.brief().equals("Sent 3 of 4 files. 1 not sent."), batch.brief());
            }
        }
        Fake lost = new Fake();
        FileBatch batch = lost.batch(2, "", 0);
        batch.step();
        lost.answer();
        lost.live = false;
        batch.step();
        check(batch.done() && batch.report(NAMES).contains("check your phone:\na.jpg\n\nNot sent:\nb.jpg")
                && lost.asked.size() == 1, "a session that ends leaves the one in flight unconfirmed");
    }

    private static void large() {
        Fake fake = new Fake();
        List<MediaData> held = new ArrayList<>();
        FileBatch batch = new FileBatch(fake, new FileBatch.Files() {
            @Override public void prepare(int index, Consumer<NativeSendFlow.File> done) {
                // The one before must be gone before this one is made.
                for (MediaData one : held) check(one.head(1).length == 0, "one large file at a time");
                if (index == 1) {
                    done.accept(null);
                    return;
                }
                MediaData data = MediaData.of(new byte[] {7});
                held.add(data);
                done.accept(new NativeSendFlow.File("v" + index, "video/mp4", data, 1, 1, new byte[0]));
            }
            @Override public String why(int index) { return "Not enough free space."; }
        }, 3, "words", 0, () -> fake.ended++);
        fake.large = true;
        batch.step();
        check(fake.sent.equals(Arrays.asList("v0 words")) && held.get(0).head(1).length == 0,
                "handed over and let go: the session has its own hold");
        fake.end(1, "confirmed");
        batch.step();
        check(fake.sent.equals(Arrays.asList("v0 words", "v2")), "what could not be made does not stop the next");
        fake.end(2, "confirmed");
        batch.step();
        check(batch.done() && batch.brief().equals("Sent 2 of 3 files. 1 not sent.")
                && batch.report(NAMES).contains("Not sent:\nb.jpg \u2014 Not enough free space."), batch.report(NAMES));
    }

    private static void halted() {
        Fake fake = new Fake();
        FileBatch batch = fake.batch(3, "", 0);
        batch.step();
        fake.answer();
        batch.halt();
        check(!batch.done(), "the one on its way is waited for");
        fake.end(1, "confirmed");
        batch.step();
        check(batch.done() && fake.asked.size() == 1 && batch.brief().equals("Sent 1 of 3 files. 2 not sent.")
                && batch.report(NAMES).contains("Stopped."), batch.report(NAMES));

        Fake reading = new Fake();
        FileBatch other = reading.batch(2, "", 0);
        other.step();
        other.halt();
        reading.answer();
        check(other.done() && reading.sent.isEmpty() && reading.wiped(), "what was being read is not sent");

        Fake waiting = new Fake();
        FileBatch held = waiting.batch(2, "", 0);
        waiting.ready = false;
        held.step();
        waiting.answer();
        held.halt();
        check(held.done() && waiting.sent.isEmpty() && waiting.wiped(), "nor what was made and not handed over");
    }

    private static void chatClosed() {
        Fake fake = new Fake();
        FileBatch batch = fake.batch(3, "", 0);
        batch.step();
        fake.answer();
        fake.open = false;
        batch.step();
        check(!batch.done(), "the one in flight is waited for");
        fake.end(1, "confirmed");
        batch.step();
        check(batch.done() && fake.sent.size() == 1 && fake.asked.size() == 1
                && batch.report(NAMES).contains("Sent:\na.jpg\n\nNot sent:\nb.jpg\nc.jpg")
                && batch.report(NAMES).contains("closed"), batch.report(NAMES));

        // Closed while the next one is being read.
        Fake reading = new Fake();
        FileBatch other = reading.batch(2, "", 0);
        other.step();
        reading.open = false;
        reading.answer();
        check(other.done() && reading.sent.isEmpty() && reading.wiped(), "what was read is wiped and not sent");
    }

    private static void stopped() {
        Fake fake = new Fake();
        FileBatch batch = fake.batch(3, "", 0);
        batch.step();
        fake.answer();
        batch.stop();
        check(batch.done() && fake.ended == 1
                && batch.brief().equals("Sent 0 of 3 files. 1 is not confirmed: check your phone. 2 not sent."),
                "in flight when the screen goes: " + batch.brief());

        Fake known = new Fake();
        FileBatch arrived = known.batch(2, "", 0);
        arrived.step();
        known.answer();
        known.end(1, "confirmed");
        arrived.stop();
        check(arrived.brief().equals("Sent 1 of 2 files. 1 not sent."), "a confirmation that came counts");

        Fake refused = new Fake();
        FileBatch no = refused.batch(2, "", 0);
        no.step();
        refused.answer();
        refused.end(1, "not_sent");
        no.stop();
        check(no.brief().equals("Sent 0 of 2 files. 2 not sent."), "a proven miss is not a doubt");

        Fake late = new Fake();
        FileBatch gone = late.batch(2, "", 0);
        gone.step();
        gone.stop();
        late.answer();
        check(late.sent.isEmpty() && late.wiped() && gone.brief().equals("Sent 0 of 2 files. 2 not sent."),
                "a file that arrives after the end is wiped, not sent");
    }

    private static void refusedAtTheDoor() {
        Fake fake = new Fake();
        fake.accept = false;
        FileBatch batch = fake.batch(2, "", 0);
        batch.step();
        fake.answer();
        check(!batch.done() && fake.sent.size() == 1 && fake.wiped() && fake.asked.size() == 2,
                "one the session does not queue is left, and the next is read");
        fake.answer();
        check(batch.done() && fake.sent.size() == 2
                && batch.report(NAMES).contains("Not sent:\na.jpg \u2014 Not sent."), batch.report(NAMES));

        Fake unreadable = new Fake();
        FileBatch broken = unreadable.batch(2, "", 0);
        broken.step();
        unreadable.waiting.remove(0).accept(null);
        check(!broken.done() && unreadable.asked.size() == 2, "a file that cannot be prepared is left out");
        unreadable.answer();
        unreadable.end(1, "confirmed");
        broken.step();
        check(broken.done() && broken.report(NAMES).contains("Could not be opened"), broken.report(NAMES));
    }
}
