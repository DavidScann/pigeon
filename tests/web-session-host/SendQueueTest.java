package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.function.BiConsumer;
import java.util.function.Consumer;
import org.messengpui.nativeapp.NativeSendFlow.Kind;
import org.messengpui.nativeapp.NativeSendFlow.Thing;
import org.messengpui.nativeapp.NativeSendFlow.Waiting;

/** Files on their way, with a scripted session and made-up files. */
public final class SendQueueTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static final class Fake implements NativeSendFlow.Sender {
        boolean online = true, refuse, left;
        long next = 1;
        final List<NativeSendFlow.File> files = new ArrayList<>();
        final List<String> threads = new ArrayList<>();
        final Map<Long, NativeSendFlow.Outcome> outcomes = new HashMap<>();
        final NativeSendFlow.Tracking tracked = new NativeSendFlow.Tracking();
        @Override public NativeSendFlow.Tracking tracking() { return tracked; }
        @Override public boolean allowed() { return true; }
        @Override public long connection() { return 1; }
        @Override public boolean online(Kind kind) { return online; }
        @Override public void checkThread(String id, Consumer<Kind> done) { done.accept(Kind.ENCRYPTED); }
        @Override public long send(String thread, Kind kind, String text) { return next++; }
        @Override public long sendFile(String thread, Kind kind, NativeSendFlow.File file) {
            if (refuse) return 0;
            files.add(file);
            threads.add(thread);
            return next++;
        }
        @Override public NativeSendFlow.Outcome outcome(long request) { return outcomes.get(request); }
        @Override public boolean live() { return !left; }
        @Override public boolean left() { return left; }
        void ends(long request, String state) { outcomes.put(request, new NativeSendFlow.Outcome(state, null, 0)); }
    }

    private static final class World implements SendQueue.World {
        final Map<Long, long[]> uploads = new HashMap<>();
        final List<Long> cancelled = new ArrayList<>();
        final List<String> settled = new ArrayList<>();
        final List<String> said = new ArrayList<>();
        int wiped;
        boolean out;
        @Override public long[] uploaded(long request) { return uploads.get(request); }
        @Override public void cancel(long request) { cancelled.add(request); }
        @Override public void settle(String set, boolean send) { settled.add(set + " " + send); }
        @Override public void wipe(NativeSendFlow.File file) { wiped++; }
        @Override public void say(String words) { said.add(words); }
        @Override public boolean signingOut() { return out; }
    }

    private static final class Maker implements SendQueue.Maker {
        final String name;
        int started, closed;
        String set;
        LargeAttachment.Watch watch;
        private BiConsumer<NativeSendFlow.File, String> done;
        Maker(String name) { this.name = name; }
        @Override public void make(LargeAttachment.Watch watch, BiConsumer<NativeSendFlow.File, String> done) {
            started++;
            this.watch = watch;
            this.done = done;
        }
        @Override public void close() { closed++; }
        @Override public Object source() { return this; }
        @Override public String set() { return set; }
        @Override public boolean joined() { return set != null; }
        void made() { done.accept(new NativeSendFlow.File(name, "image/jpeg", new byte[] {1}, false, 4, 3, new byte[0]), null); }
        void fails(String why) { done.accept(null, why); }
    }

    private final Fake session = new Fake();
    private final World world = new World();
    private final SendQueue queue = new SendQueue(world);
    private final NativeSendFlow chat = new NativeSendFlow(session, () -> { });

    private SendQueueTest() { chat.open("100"); }

    private Maker add(String name, String reply) {
        Maker maker = new Maker(name);
        check(queue.add(chat, "100", Thing.PHOTO, "", reply, "picture of " + name, false, maker) != null, "takes " + name);
        queue.step();
        return maker;
    }

    private List<Waiting> rows() { return chat.waiting(id -> false); }

    private static void order() {
        SendQueueTest t = new SendQueueTest();
        Maker a = t.add("a", "m1"), b = t.add("b", null);
        check(t.rows().size() == 2 && t.rows().get(0).making() && t.rows().get(0).picture != null, "both stand in the chat at once");
        check(a.started == 1 && b.started == 0, "one is made ready at a time");
        check(t.rows().get(0).trip.done() < 0 && t.rows().get(0).trip.stoppable(), "nothing is known yet, and it can be stopped");
        a.made();
        check(b.started == 1 && t.session.files.size() == 1 && "m1".equals(t.session.files.get(0).reply), "handed over with its quote");
        check(!t.rows().get(0).making() && t.rows().get(0).picture != null, "the row stays, with its picture");
        b.made();
        check(t.session.files.get(1).name.equals("b") && t.world.wiped == 2, "in the order of the presses, each let go of");
        t.session.ends(1, "confirmed");
        t.session.ends(2, "confirmed");
        t.queue.step();
        check(!t.queue.busy(), "over");
    }

    private static void taken() {
        SendQueueTest t = new SendQueueTest();
        Maker a = t.add("a", null), b = t.add("b", null), c = t.add("c", null);
        t.rows().get(1).trip.stop();
        check(t.rows().size() == 2 && b.closed == 1 && b.started == 0, "one that waits goes at once");
        t.rows().get(0).trip.stop();
        check(a.watch.cancelled() && a.closed == 1 && t.rows().size() == 1, "one being made is told");
        a.made();
        check(t.session.files.isEmpty() && t.world.wiped == 1 && c.started == 1, "what still came is not sent, and the next goes on");
        c.made();
        t.world.uploads.put(1L, new long[] {30, 60});
        check(Math.abs(t.rows().get(0).trip.done() - .5f) < .01f, "half of it is uploaded");
        t.rows().get(0).trip.stop();
        check(t.world.cancelled.size() == 1 && t.world.cancelled.get(0) == 1, "an upload is cancelled by the session");
    }

    /** Another account was added and opened while files were on their way. */
    private static void left() {
        SendQueueTest t = new SendQueueTest();
        Maker a = t.add("a", null), b = t.add("b", null);
        t.session.online = false;
        a.made();
        t.session.left = true;
        Fake other = new Fake();
        NativeSendFlow fresh = new NativeSendFlow(other, () -> { });
        fresh.open("200");
        Maker c = new Maker("c");
        check(t.queue.add(fresh, "200", Thing.PHOTO, "", null, null, false, c) != null, "the open account takes one");
        t.queue.step();
        check(c.started == 1 && b.started == 0 && t.session.files.isEmpty(), "it does not wait for the other one's");
        c.made();
        other.ends(1, "confirmed");
        t.queue.step();
        check(other.files.size() == 1 && !t.queue.busy(), "nothing is left on its way");
        check(t.rows().size() == 2 && !t.rows().get(0).making() && a.closed == 0 && b.closed == 0, "the rows are there to be tried again");
    }

    private static void failure() {
        SendQueueTest t = new SendQueueTest();
        Maker a = t.add("a", null);
        a.fails("Too large");
        check(t.world.said.contains("Too large") && t.rows().get(0).unsent(), "it says why, and the row stays");
        check(t.chat.canRetry(t.rows().get(0)) && a.closed == 0, "its source is kept");
        t.chat.retry(t.rows().get(0));
        t.queue.step();
        check(a.started == 2 && !t.rows().get(0).unsent(), "made ready again");
        a.made();
        check(t.session.files.size() == 1, "and sent once");
        SendQueueTest gone = new SendQueueTest();
        Maker b = gone.add("b", null);
        b.fails(null);
        gone.chat.discard(gone.rows().get(0));
        check(gone.rows().isEmpty() && b.closed == 1, "deleted by hand");
    }

    private static void apart() {
        SendQueueTest t = new SendQueueTest();
        Maker a = t.add("a", null);
        t.chat.open("200");
        a.made();
        check(t.session.threads.get(0).equals("100"), "it goes where it was sent off, whatever is open now");
        t.session.online = false;
        Maker b = new Maker("b");
        t.chat.open("100");
        t.session.online = true;
        check(t.queue.add(t.chat, "100", Thing.PHOTO, "", null, null, false, b) != null, "again");
        t.queue.step();
        t.session.online = false;
        b.made();
        t.queue.step();
        check(t.session.files.size() == 1 && t.queue.busy() && !t.rows().get(t.rows().size() - 1).unsent(), "it waits for a connection");
        t.session.online = true;
        t.queue.step();
        check(t.session.files.size() == 2, "and goes then");
    }

    private static void bounds() {
        SendQueueTest t = new SendQueueTest();
        List<Maker> all = new ArrayList<>();
        for (int i = 0; i < 5; i++) all.add(t.add("f" + i, null));
        for (int i = 0; i < 4; i++) all.get(i).made();
        check(t.session.files.size() == SendQueue.UNDER_WAY && all.get(4).started == 0, "only so many are held in memory");
        t.session.ends(1, "confirmed");
        t.queue.step();
        check(t.session.files.size() == 4 && all.get(4).started == 1, "one ended, one more goes");
        t.world.out = true;
        t.queue.step();
        check(all.get(4).watch.cancelled(), "signing out stops what is being made");
    }

    /** Four pictures for a chat that takes them as one message. */
    private static void joined() {
        SendQueueTest t = new SendQueueTest();
        List<Maker> all = new ArrayList<>();
        for (int i = 0; i < 4; i++) {
            Maker one = new Maker("p" + i);
            one.set = "SET 4 " + i;
            all.add(one);
            check(t.queue.add(t.chat, "100", Thing.PHOTO, "", null, "picture", false, one) != null, "takes one of four");
        }
        t.queue.step();
        for (int i = 0; i < 3; i++) {
            all.get(i).made();
            t.session.ends(i + 1, "held");
            t.queue.step();
        }
        check(t.world.settled.isEmpty(), "nothing goes before all are there");
        all.get(3).made();
        check(t.session.files.size() == 4, "those that are held take no room");
        t.queue.step();
        check(t.world.settled.isEmpty(), "the last is still being uploaded");
        t.session.ends(4, "not_sent");
        t.queue.step();
        check(t.world.settled.size() == 1 && t.world.settled.get(0).endsWith(" false"), "one failed, so none goes");
        for (int i = 1; i < 4; i++) t.session.ends(i, "not_sent");
        t.queue.step();
        check(!t.queue.busy() && t.rows().size() == 4 && t.rows().get(0).unsent(), "all can be tried again");
        t.world.settled.clear();
        check(t.chat.retry(t.rows().get(2)), "one press");
        for (Waiting row : t.rows()) check(row.making(), "tries all of them again");
        check("p0".equals(((Maker) all.get(0)).name) && t.rows().get(0).setIndex == 0, "in their order");
        for (int i = 0; i < 4; i++) {
            all.get(i).made();
            t.session.ends(5 + i, "held");
        }
        t.queue.step();
        check(t.world.settled.size() == 1 && t.world.settled.get(0).endsWith(" true"), "all are there, so they go");
        for (int i = 5; i < 9; i++) t.session.ends(i, "confirmed");
        t.queue.step();
        check(!t.queue.busy() && all.get(0).closed == 1, "over");
        // One taken back no longer holds up the other.
        SendQueueTest two = new SendQueueTest();
        Maker a = new Maker("a"), b = new Maker("b");
        a.set = "TWO 2 0"; b.set = "TWO 2 1";
        two.queue.add(two.chat, "100", Thing.PHOTO, "", null, null, false, a);
        two.queue.add(two.chat, "100", Thing.PHOTO, "", null, null, false, b);
        two.queue.step();
        a.made();
        two.session.ends(1, "held");
        two.rows().get(1).trip.stop();
        b.fails(null);
        two.queue.step();
        check(two.world.settled.contains("TWO 2 0 true"), "the rest goes without it");
    }

    public static void main(String[] args) {
        order();
        taken();
        failure();
        left();
        apart();
        bounds();
        joined();
        System.out.println("PASS SendQueueTest (" + checks + " checks)");
    }
}
