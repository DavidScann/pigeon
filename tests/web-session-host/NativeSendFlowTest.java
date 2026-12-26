package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;
import java.util.function.Predicate;
import org.messengpui.nativeapp.NativeSendFlow.Kind;

/** The send bar's rules with a scripted session. Synthetic ids and texts only. */
public final class NativeSendFlowTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    /** A session that records every call and answers only when told to. */
    private static final class Fake implements NativeSendFlow.Sender {
        boolean allowed = true, live = true;
        Kind kind = Kind.ENCRYPTED, sentKind;
        long next = 1;
        boolean refuse;
        final List<String> sent = new ArrayList<>();
        final List<String> typing = new ArrayList<>();
        @Override public void typing(String thread, Kind kind, boolean active) { typing.add(thread+"|"+kind+"|"+active); }
        final Map<Long, NativeSendFlow.Outcome> outcomes = new HashMap<>();
        /** Which saved message each request is, by "session:request". */
        final Map<String, String> savedAs = new HashMap<>();
        final NativeSendFlow.Tracking tracked = new NativeSendFlow.Tracking();
        long connection = 1;
        @Override public NativeSendFlow.Tracking tracking() { return tracked; }
        @Override public long connection() { return allowed ? connection : 0; }
        @Override public String savedAs(long session, long request) { return savedAs.get(session + ":" + request); }
        final List<Consumer<Kind>> pendingChecks = new ArrayList<>();

        @Override public boolean allowed() { return allowed; }
        @Override public void checkThread(String id, Consumer<Kind> done) { pendingChecks.add(done); }
        @Override public long send(String thread, Kind kind, String text) {
            if (refuse) return 0;
            sentKind = kind;
            sent.add(thread + "|" + text);
            return next++;
        }
        @Override public long large(String thread, Kind kind, String emoji, int size) {
            if (refuse) return 0;
            sentKind = kind;
            sent.add(thread + "|large|" + size + "|" + emoji);
            return next++;
        }
        final List<NativeSendFlow.File> files = new ArrayList<>();
        @Override public long sticker(String thread,String source,String id,long expected,String reply) {
            sent.add(thread + "|catalog|" + source + "|" + id + "|" + expected);
            return next++;
        }
        @Override public long listedSticker(String thread, long sticker, String reply) {
            if (refuse) return 0;
            sent.add(thread + "|listed|" + sticker);
            return next++;
        }
        @Override public long reply(String thread, Kind kind, String target, String text) {
            return send(thread,kind,target + "|" + text);
        }
        @Override public long sendFile(String thread, Kind kind, NativeSendFlow.File file) {
            sentKind = kind;
            files.add(file);
            sent.add(thread + "|file");
            return next++;
        }
        @Override public long location(String thread, double latitude, double longitude, String reply) {
            if (refuse) return 0;
            sent.add(thread + "|location|" + latitude + "|" + longitude);
            return next++;
        }
        @Override public long react(String thread, Kind kind, String messageId, String emoji) {
            sentKind = kind;
            if (refuse) return 0;
            sent.add(thread + "|react|" + messageId + "|" + emoji);
            return next++;
        }
        @Override public long edit(String thread, Kind kind, String messageId, String newText) {
            if (refuse) return 0;
            sentKind=kind;
            sent.add(thread + "|edit|" + messageId + "|" + newText);
            return next++;
        }
        @Override public long unsend(String thread, Kind kind, String messageId) {
            if (refuse) return 0;
            sentKind=kind;
            sent.add(thread + "|unsend|" + messageId);
            return next++;
        }
        @Override public NativeSendFlow.Outcome outcome(long request) { return outcomes.get(request); }
        @Override public boolean live() { return live; }
        /** For a chat whose messages wait: the ID each request went out with, and what is told as changed. */
        boolean keeps, online = true;
        long ids = 500, named;
        int kept;
        final List<Long> names = new ArrayList<>();
        @Override public boolean keeps() { return keeps; }
        @Override public boolean online(Kind kind) { return allowed && online; }
        @Override public long newId() { return ids++; }
        @Override public void name(long id) { named = id; if (id != 0) names.add(id); }
        @Override public void kept(NativeSendFlow.Tracking tracked) { ++kept; }
        void answerCheck() { pendingChecks.remove(0).accept(kind); }
    }

    private static NativeSendFlow.Outcome out(String state, String reason, long code) {
        return new NativeSendFlow.Outcome(state, reason, code);
    }

    private static NativeSendFlow ready(Fake fake, int[] redraws) {
        NativeSendFlow flow = new NativeSendFlow(fake, () -> redraws[0]++);
        flow.open("100");
        check(!flow.visible(), "hidden until the thread was checked");
        fake.answerCheck();
        check(flow.visible() && flow.canSend(), "shown for a one-to-one chat");
        return flow;
    }

    private static NativeSendFlow.File file(String mime, boolean sticker, boolean voice, String caption) {
        return new NativeSendFlow.File("name", mime, new byte[]{1}, sticker, false, voice, 0, 0, new byte[0])
                .withCaption(caption);
    }

    private static final Predicate<String> NOTHING = id -> false;

    private static Predicate<String> only(String... ids) {
        return id -> Arrays.asList(ids).contains(id);
    }

    private static String words(List<NativeSendFlow.Waiting> rows) {
        StringBuilder all = new StringBuilder();
        for (NativeSendFlow.Waiting row : rows) all.append(row.words).append(row.confirmed() ? "+" : "?").append(';');
        return all.toString();
    }

    /** A flow whose chat draws the rows, with a clock the test moves. */
    private static NativeSendFlow drawing(Fake fake, long[] now) {
        NativeSendFlow flow = ready(fake, new int[1]);
        flow.clock = () -> now[0];
        flow.drawn(true);
        return flow;
    }

    private static Fake keeping() {
        Fake fake = new Fake();
        fake.keeps = true;
        return fake;
    }

    /** Written without a connection: it stands in the chat, and goes in its order once there is one. */
    private static void waits() {
        Fake fake = keeping();
        NativeSendFlow flow = drawing(fake, new long[]{1000});
        fake.online = false;
        check(!flow.canSend() && flow.canWrite() && flow.canWrite("100") && !flow.canWrite("101"),
                "a chat can be written in without a connection");
        check(flow.submit("one") && flow.submitReply("100", "m1", "two") && !flow.submit("  "), "taken");
        List<NativeSendFlow.Waiting> rows = flow.waiting(NOTHING);
        check(fake.sent.isEmpty() && rows.size() == 2 && rows.get(0).later() && rows.get(1).later()
                && !rows.get(0).unsent() && fake.kept > 0, "shown at once, and nothing left");
        flow.close();
        check(flow.apart() != null && fake.tracked.busy(), "it waits with the chat closed");
        fake.online = true;
        NativeSendFlow none = new NativeSendFlow(fake, null);
        none.refresh();
        none.refresh();
        check(fake.sent.equals(Arrays.asList("100|one")), "the second waits for the answer to the first");
        fake.outcomes.put(1L, out("not_sent", "device_lookup_failed", 0));
        none.refresh();
        check(fake.sent.size() == 1, "which failed, so nothing passes it");
        none.clock = () -> Long.MAX_VALUE / 2;
        none.refresh();
        fake.outcomes.put(2L, out("confirmed", null, 0));
        none.refresh();
        fake.sent.remove(0);
        fake.names.remove(0);
        check(fake.sent.equals(Arrays.asList("100|one", "100|m1|two")) && fake.names.equals(Arrays.asList(500L, 501L))
                && fake.named == 0, "and goes in its order, each by its own ID, with no chat open");
        fake.outcomes.put(3L, out("confirmed", null, 0));
        none.refresh();
        check(!fake.tracked.busy() && fake.tracked.texts().isEmpty() && fake.sent.size() == 2, "once");
    }

    /** What a lost connection left open goes again as itself; what was refused does not. */
    private static void goesAgain() {
        Fake fake = keeping();
        NativeSendFlow flow = drawing(fake, new long[]{1000});
        flow.submit("one");
        flow.submit("two");
        check(fake.sent.size() == 2, "at once with a connection");
        fake.online = false;
        fake.outcomes.put(1L, out("unconfirmed", "connection_closed", 0));
        fake.outcomes.put(2L, out("rejected", null, 5));
        flow.refresh();
        List<NativeSendFlow.Waiting> rows = flow.waiting(NOTHING);
        check(rows.size() >= 1 && rows.get(0).later() && rows.get(0).words.equals("one") && fake.sent.size() == 2,
                "the unanswered one waits");
        fake.online = true;
        flow.refresh();
        check(fake.sent.size() == 3 && fake.sent.get(2).equals("100|one") && fake.names.get(2).equals(fake.names.get(0)),
                "and goes again by the ID it had; the refused one does not");

        // The chat turns out to hold it, under its ID: it has arrived.
        fake = keeping();
        flow = drawing(fake, new long[]{1000});
        flow.submit("one");
        fake.outcomes.put(1L, out("unconfirmed", "timed_out", 0));
        fake.online = false;
        flow.refresh();
        check(flow.waiting(NOTHING).size() == 1 && flow.waiting(only("500")).isEmpty() && !fake.tracked.busy(), "not drawn twice");
        fake.online = true;
        flow.refresh();
        check(fake.sent.size() == 1, "nor sent again");
        flow.submit("two");
        check(flow.waiting(only("501")).isEmpty(), "the same while it is on its way");
        fake.outcomes.put(2L, out("unconfirmed", "timed_out", 0));
        flow.refresh();
        check(fake.sent.size() == 2 && flow.confirmed() && !flow.unknown(), "and then no answer is needed");

        // The session itself ended: another connection, whose numbers begin again.
        fake = keeping();
        flow = drawing(fake, new long[]{1000});
        flow.submit("one");
        fake.connection = 2;
        fake.live = true;
        flow.recheck("100");
        fake.answerCheck();
        flow.submit("two");
        check(fake.sent.equals(Arrays.asList("100|one", "100|one")), "the older one first");
        fake.outcomes.put(2L, out("confirmed", null, 0));
        flow.refresh();
        check(java.util.Collections.frequency(fake.sent, "100|one") == 2 && java.util.Collections.frequency(fake.sent, "100|two") == 1
                && fake.names.get(0).equals(500L) && java.util.Collections.frequency(fake.names, 500L) == 2,
                "over a new connection too: " + fake.sent + fake.names);
    }

    /** One that fails with a connection there is not tried for ever, and can then be retried or deleted. */
    private static void givesUp() {
        Fake fake = keeping();
        long[] now = {1000};
        NativeSendFlow flow = drawing(fake, now);
        flow.submit("one");
        fake.outcomes.put(1L, out("not_sent", "transmit_failed", 0));
        flow.refresh();
        flow.refresh();
        check(fake.sent.size() == 1 && flow.nextTry() == 1000, "not at once: the connection is there and no use");
        for (int i = 0; i < 30; i++) {
            now[0] += 40_000;
            for (long id = 1; id < fake.next; id++) fake.outcomes.put(id, out("not_sent", "transmit_failed", 0));
            flow.refresh();
        }
        List<NativeSendFlow.Waiting> rows = flow.waiting(NOTHING);
        int tried = fake.sent.size();
        check(tried > 1 && tried <= 8 && rows.size() == 1 && rows.get(0).unsent() && !fake.tracked.busy(),
                "a bounded number of times: " + tried);
        check(fake.tracked.texts().size() == 1 && fake.tracked.texts().get(0).failed, "its text is kept");
        check(flow.canRetry(rows.get(0)) && flow.retry(rows.get(0)) && fake.sent.size() == tried + 1
                && fake.names.get(tried).equals(500L), "a retry by hand is the same message");
        fake.online = false;
        flow.submit("two");
        rows = flow.waiting(NOTHING);
        flow.discard(rows.get(rows.size() - 1));
        fake.online = true;
        flow.refresh();
        check(!fake.sent.contains("100|two"), "one that waits can be deleted");
    }

    /** The app ended meanwhile. */
    private static void restores() {
        Fake fake = keeping();
        NativeSendFlow flow = drawing(fake, new long[]{1000});
        flow.submit("on its way");
        fake.online = false;
        flow.submit("waits");
        List<NativeSendFlow.Saved> kept = fake.tracked.texts();
        check(kept.size() == 2 && kept.get(0).id == 500 && kept.get(1).id == 501, "both are kept");

        Fake next = keeping();
        next.tracked.restore(kept);
        next.tracked.restore(kept);
        NativeSendFlow after = new NativeSendFlow(next, null);
        after.refresh();
        next.outcomes.put(1L, out("confirmed", null, 0));
        after.refresh();
        check(next.sent.equals(Arrays.asList("100|on its way", "100|waits")) && next.names.equals(Arrays.asList(500L, 501L)),
                "they go once each, in their order, as themselves: " + next.sent + next.names);

        Fake late = keeping();
        kept.get(0).sentAtMs -= NativeSendFlow.LATER_MS + 1000;
        late.tracked.restore(kept);
        new NativeSendFlow(late, null).refresh();
        check(late.sent.equals(Arrays.asList("100|waits")) && late.tracked.texts().get(0).failed,
                "what is a day old asks the person first");
    }

    /** A sender that does not keep messages is as strict as ever. */
    private static void keepsNothing() {
        Fake fake = new Fake();
        NativeSendFlow flow = drawing(fake, new long[]{1000});
        flow.submit("one");
        fake.outcomes.put(1L, out("unconfirmed", "connection_closed", 0));
        flow.refresh();
        flow.refresh();
        check(fake.sent.size() == 1 && fake.names.isEmpty() && fake.tracked.texts().isEmpty(), "no second request");
        fake.online = false;
        check(!flow.canWrite() && !flow.submit("two"), "and nothing waits");
    }

    private static void reasons() {
        for (String reason : new String[]{"not_connected", "upload_failed", "bundle_timed_out"})
            check(NativeE2eeText.sendGoesAgain("not_sent", reason), reason);
        check(NativeE2eeText.sendGoesAgain("unconfirmed", null) && !NativeE2eeText.sendGoesAgain("rejected", null)
                && !NativeE2eeText.sendGoesAgain("confirmed", null) && !NativeE2eeText.sendGoesAgain("not_sent", "too_large")
                && !NativeE2eeText.sendGoesAgain("not_sent", null), "only what a connection can mend");
    }

    private static void savedText() {
        NativeSendFlow.Saved text = new NativeSendFlow.Saved();
        text.thread = "100"; text.words = "xin chào \"🐦\"\n"; text.reply = "m1"; text.kind = Kind.ENCRYPTED;
        text.sentAtMs = 7; text.id = -5_000_000_000_000_000_001L; text.heldSize = 2; text.unsure = true;
        NativeSendFlow.Saved plain = new NativeSendFlow.Saved();
        plain.thread = "101"; plain.words = "b"; plain.kind = Kind.PLAIN; plain.id = 9;
        List<NativeSendFlow.Saved> read = SavedSends.decode(SavedSends.encode(Arrays.asList(text, plain)));
        NativeSendFlow.Saved one = read.get(0);
        check(read.size() == 2 && one.words.equals(text.words) && one.reply.equals("m1") && one.id == text.id
                && one.kind == Kind.ENCRYPTED && one.sentAtMs == 7 && one.heldSize == 2 && one.unsure && !one.failed
                && read.get(1).reply == null, "written and read back");
        check(SavedSends.encode(new ArrayList<>()).isEmpty() && SavedSends.decode("").isEmpty()
                && SavedSends.decode("[{\"t\":").isEmpty(), "nothing, or damaged");
        plain.words = "x".repeat(15_000);
        check(SavedSends.decode(SavedSends.encode(Arrays.asList(plain, plain, plain))).size() == 1, "bounded");
    }

    /** A place goes once, into the open encrypted chat only, with a row until it is saved. */
    private static void location() {
        Fake fake = new Fake();
        NativeSendFlow flow = drawing(fake, new long[]{1000});
        check(!flow.submitLocation("101", 1, 2) && !flow.submitLocation("100", 0, 0)
                && !flow.submitLocation("100", Double.NaN, 2) && fake.sent.isEmpty(), "another chat or no point");
        check(flow.submitLocation("100", 1.5, 2) && fake.sent.equals(Arrays.asList("100|location|1.5|2.0")),
                "a place is one request");
        List<NativeSendFlow.Waiting> rows = flow.waiting(NOTHING);
        check(rows.size() == 1 && rows.get(0).thing == NativeSendFlow.Thing.LOCATION && rows.get(0).words.isEmpty(),
                "with a row that holds no coordinates");
        check(flow.shows("100") && !flow.shows("101") && !flow.shows(null), "the chat on screen");
        flow.close();
        check(!flow.shows("100"), "and not once it is left");

        Fake open = new Fake();
        open.kind = Kind.PLAIN;
        NativeSendFlow plain = ready(open, new int[1]);
        check(!plain.submitLocation("100", 1.5, 2) && open.sent.isEmpty(), "never into a plain chat");
    }

    /** Several on their way at once: each is one request, and each ends on its own. */
    private static void severalAtOnce() {
        long[] now = { 1000 };
        Fake fake = new Fake();
        NativeSendFlow flow = drawing(fake, now);
        check(flow.submit("a") && flow.submitReply("100", "m0", "b") && flow.submit("c")
                && fake.sent.equals(Arrays.asList("100|a", "100|m0|b", "100|c")), "in the order they were pressed");
        check(words(flow.waiting(NOTHING)).equals("a?;b?;c?;") && flow.request() == 3, "a row for each");
        fake.outcomes.put(1L, out("confirmed", null, 0));
        fake.outcomes.put(3L, out("confirmed", null, 0));
        flow.refresh();
        check(words(flow.waiting(NOTHING)).equals("a+;b?;c+;") && flow.sending(), "answered in any order");
        // The one in the middle never left. The box may have other text, and c is there already: it stays in place.
        check(flow.submit("d"), "and another");
        fake.outcomes.put(2L, out("not_sent", "not_connected", 0));
        flow.refresh();
        List<NativeSendFlow.Waiting> rows = flow.waiting(NOTHING);
        check(words(rows).equals("a+;b?;c+;d?;") && rows.get(1).unsent() && flow.takeRestore() == null,
                "unsent text keeps its place");
        check(flow.line().startsWith("Not delivered") && !flow.confirmed(), "and it is said");
        fake.outcomes.put(4L, out("confirmed", null, 0));
        flow.refresh();
        check(flow.line().startsWith("Not delivered") && !flow.sending(), "a later success does not hide it");
        now[0] += 60_000;
        flow.expire();
        for (int i = 0; i < 5; i++) flow.refresh();
        rows = flow.waiting(NOTHING);
        check(words(rows).equals("b?;") && fake.sent.size() == 4, "it waits as long as it takes, and is never sent by itself");

        fake.refuse = true;
        check(flow.canRetry(rows.get(0)) && !flow.retry(rows.get(0)) && words(flow.waiting(NOTHING)).equals("b?;")
                && flow.takeRestore() == null, "a refused retry keeps the row");
        fake.refuse = false;
        check(flow.retry(rows.get(0)) && fake.sent.get(4).equals("100|m0|b") && !flow.retry(rows.get(0))
                && fake.sent.size() == 5, "one tap, one request, still a reply");
        check(flow.waiting(NOTHING).size() == 1 && !flow.waiting(NOTHING).get(0).unsent(), "on its way now");
        fake.outcomes.put(5L, out("unconfirmed", "timed_out", 0));
        flow.refresh();
        check(flow.waiting(NOTHING).size() == 1 && flow.waiting(NOTHING).get(0).unsure() && flow.unknown()
                && flow.takeRestore() == null && fake.sent.size() == 5, "an unknown one keeps its words, and only a tap sends them");
        long pressed = System.currentTimeMillis();
        flow.arrived((words, since) -> words.equals("other") || pressed - 600_000 >= since);
        check(flow.waiting(NOTHING).size() == 1, "not for other words, nor for an older message");
        flow.arrived((words, since) -> words.equals("b") && pressed >= since);
        check(flow.waiting(NOTHING).isEmpty(), "it arrived after all: the chat has it");

        // Text that comes back to a box with other text in it stays in the chat; so does one whose chat was left.
        check(flow.submit("x"), "pressed");
        fake.outcomes.put(6L, out("not_sent", "not_connected", 0));
        flow.refresh();
        flow.parkRestore();
        check(flow.takeRestore() == null && flow.waiting(NOTHING).get(0).unsent(), "not lost under other text");
        flow.discard(flow.waiting(NOTHING).get(0));
        check(flow.waiting(NOTHING).isEmpty(), "until the person lets go of it");
        check(flow.submit("y"), "pressed");
        flow.open("200");
        fake.answerCheck();
        fake.outcomes.put(7L, out("not_sent", "not_connected", 0));
        flow.refresh();
        check(flow.waiting(NOTHING).isEmpty() && flow.takeRestore() == null, "nothing of it in another chat");
        fake.kind = Kind.PLAIN;
        flow.open("100");
        fake.answerCheck();
        rows = flow.waiting(NOTHING);
        check(words(rows).equals("y?;") && !flow.canRetry(rows.get(0)) && !flow.retry(rows.get(0)),
                "back in its chat, but never over another route");

        // The bound of the session, and requests of a session that ended.
        Fake full = new Fake();
        flow = ready(full, new int[1]);
        for (int i = 0; i < NativeSendFlow.MAX_JOBS; i++) check(flow.submit("m" + i), "room for " + i);
        check(!flow.canSend() && !flow.submit("over") && full.sent.size() == NativeSendFlow.MAX_JOBS, "no more than that");
        full.outcomes.put(1L, out("confirmed", null, 0));
        flow.refresh();
        check(flow.canSend(), "room again after one answer");
        full.live = false;
        flow.refresh();
        check(!flow.sending() && flow.unknown() && flow.waiting(NOTHING).stream().allMatch(row -> row.unsure() || row.confirmed()),
                "an ended session leaves none waiting, and keeps the words of those it says nothing of");
    }

    /** One row from the press until its saved message is on screen, and every other way it ends. */
    private static void waitingRows() {
        long[] now = { 1000 };
        Fake fake = new Fake();
        NativeSendFlow flow = drawing(fake, now);
        check(flow.waiting(NOTHING).isEmpty(), "nothing waits before a press");
        check(flow.submit("one") && words(flow.waiting(NOTHING)).equals("one?;"), "a row from the press");
        check(flow.line().isEmpty() && flow.progress().equals("Sending\u2026"), "the row says it, not the line");
        check(flow.hear() && !flow.hear(), "a screen reader is told once");
        // Words are never what a row is matched by.
        check(words(flow.waiting(only("one"))).equals("one?;"), "a row with no ID is not matched");
        fake.outcomes.put(1L, out("confirmed", null, 0));
        flow.refresh();
        check(words(flow.waiting(NOTHING)).equals("one+;") && flow.line().isEmpty() && flow.progress().equals("Sent"),
                "confirmed: the ring takes a check and the line stays empty");
        check(flow.hear() && !flow.hear(), "told that it was sent, once");
        fake.savedAs.put("1:1", "m1");
        check(words(flow.waiting(only("other"))).equals("one+;"), "another saved message is not this one");
        check(flow.waiting(only("m1")).isEmpty() && flow.line().isEmpty() && flow.nextExpiry() < 0,
                "saved: the row is done with and nothing is written afterwards");
        now[0] += 60_000;
        flow.expire();
        check(flow.line().isEmpty(), "nor later");

        // The saved message can come before the confirmation.
        check(flow.submit("two"), "pressed");
        fake.savedAs.put("1:2", "m2");
        check(flow.waiting(only("m2")).isEmpty() && flow.sending() && flow.line().isEmpty(),
                "handed over while the request still runs");
        check(flow.nextExpiry() < 0, "nothing to give up on");
        fake.outcomes.put(2L, out("confirmed", null, 0));
        flow.refresh();
        check(flow.line().isEmpty() && flow.progress().equals("Sent") && flow.hear(), "still said once, not written");

        // ...and a saved row does not hide that the request ended badly.
        check(flow.submit("three"), "pressed");
        fake.savedAs.put("1:3", "m3");
        flow.waiting(only("m3"));
        fake.outcomes.put(3L, out("unconfirmed", "timed_out", 0));
        flow.refresh();
        check(flow.line().equals("Not confirmed \u2014 check your phone"), "an unknown result is written");

        // Confirmed, but never saved: the row waits a few seconds, then the line says what is known.
        check(flow.submit("four"), "pressed");
        check(flow.nextExpiry() < 0, "a request in flight has no time limit of its own here");
        now[0] += 60_000;
        flow.expire();
        check(words(flow.waiting(NOTHING)).equals("four?;"), "so it stays while in flight");
        fake.outcomes.put(4L, out("confirmed", null, 0));
        flow.refresh();
        check(flow.nextExpiry() == NativeSendFlow.SAVED_WAIT_MS, "from the confirmation");
        now[0] += NativeSendFlow.SAVED_WAIT_MS - 1;
        flow.expire();
        check(words(flow.waiting(NOTHING)).equals("four+;") && flow.nextExpiry() == 1 && flow.line().isEmpty(),
                "not a moment early");
        now[0] += 1;
        flow.expire();
        check(flow.waiting(NOTHING).isEmpty() && flow.line().equals("Sent") && flow.nextExpiry() < 0,
                "gone, and the line says it was sent");

        // Refused, rejected, not sent and unconfirmed: words, no row and no check.
        fake.refuse = true;
        check(!flow.submit("five") && flow.waiting(NOTHING).isEmpty() && flow.line().startsWith("Not sent."),
                "refused: nothing was queued and nothing waits");
        fake.refuse = false;
        long request = 5;
        for (String state : new String[]{"rejected", "not_sent", "unconfirmed"}) {
            check(flow.submit(state), "pressed");
            fake.outcomes.put(request++, out(state, "not_connected", 0));
            flow.refresh();
            boolean unsure = state.equals("unconfirmed");
            check(flow.waiting(NOTHING).size() == (unsure ? 1 : 0) && !flow.line().isEmpty() && !flow.line().equals("Sent")
                    && flow.progress().isEmpty() && !flow.hear(), state + " ends the row and is written");
            check(unsure ? flow.takeRestore() == null : state.equals(flow.takeRestore()), state + ": the words are not lost");
            if (unsure) flow.discard(flow.waiting(NOTHING).get(0));
        }

        // The session goes away under a request.
        check(flow.submit("gone"), "pressed");
        fake.live = false;
        flow.refresh();
        check(flow.waiting(NOTHING).get(0).unsure() && flow.line().equals("Not confirmed \u2014 check your phone"),
                "session gone: the row ends as unconfirmed");
        flow.discard(flow.waiting(NOTHING).get(0));
        fake.live = true;

        // Leaving the chat and coming back, and a new screen on the same account.
        fake.kind = Kind.ENCRYPTED;
        check(flow.submit("kept"), "pressed");
        flow.close();
        check(flow.waiting(NOTHING).isEmpty(), "no open chat, no rows");
        flow.open("200");
        fake.answerCheck();
        check(flow.waiting(NOTHING).isEmpty() && flow.line().isEmpty(), "another chat shows none of them");
        flow.open("100");
        check(words(flow.waiting(NOTHING)).equals("kept?;"), "there at once on the way back");
        fake.answerCheck();
        NativeSendFlow turned = new NativeSendFlow(fake, null);
        turned.clock = () -> now[0];
        turned.drawn(true);
        turned.open("100");
        fake.answerCheck();
        check(words(turned.waiting(NOTHING)).equals("kept?;") && turned.line().isEmpty(), "and on a new screen");
        check(turned.progress().equals("Sending\u2026"), "the same send");
        fake.outcomes.put(9L, out("confirmed", null, 0));
        turned.close();
        turned.refresh();
        now[0] += 60_000;
        turned.expire();
        turned.open("100");
        fake.answerCheck();
        // Confirmed long ago while away. A read page is asked first, so it can still take its place.
        fake.savedAs.put("1:9", "m9");
        check(turned.waiting(only("m9")).isEmpty() && turned.line().isEmpty(), "found saved on the way back");

        // A second message right after the first: two rows, each handed over on its own.
        Fake pair = new Fake();
        flow = drawing(pair, now);
        check(flow.submit("first"), "pressed");
        pair.outcomes.put(1L, out("confirmed", null, 0));
        flow.refresh();
        check(flow.submit("second") && words(flow.waiting(NOTHING)).equals("first+;second?;"), "both wait, in order");
        check(flow.progress().equals("Sending\u2026") && flow.hear(), "the newest is what is spoken");
        pair.savedAs.put("1:1", "a");
        check(words(flow.waiting(only("a"))).equals("second?;") && flow.line().isEmpty(), "the first takes its place");

        // A new session counts its requests from one again; an old row never takes a new session's ID.
        Fake again = new Fake();
        flow = drawing(again, now);
        check(flow.submit("old"), "pressed");
        again.connection = 2;
        again.savedAs.put("2:1", "other");
        check(words(flow.waiting(only("other"))).equals("old?;"), "asked of the session that took it");

        // A chat that does not draw the rows writes the progress as before.
        Fake away = new Fake();
        flow = drawing(away, now);
        check(flow.drawn(false) && !flow.drawn(false), "told only of a change");
        check(flow.submit("x") && flow.line().equals("Sending\u2026"), "written while no row is drawn");
        flow.drawn(true);
        check(flow.line().isEmpty(), "and not once it is");

        // Reactions, edits and unsends have no row and keep their line.
        Fake other = new Fake();
        flow = drawing(other, now);
        check(flow.submitReaction("100", "m", "\uD83D\uDC4D") && flow.waiting(NOTHING).isEmpty()
                && flow.line().equals("Sending\u2026"), "reaction");
        other.outcomes.put(1L, out("confirmed", null, 0));
        flow.refresh();
        check(flow.line().equals("Sent"), "its outcome is written");
        check(flow.submitEdit("100", "m", "new") && flow.waiting(NOTHING).isEmpty() && !flow.line().isEmpty(), "edit");
        other.outcomes.put(2L, out("confirmed", null, 0));
        flow.refresh();
        check(flow.submitUnsend("100", "m") && flow.waiting(NOTHING).isEmpty() && !flow.line().isEmpty(), "unsend");

        // A reply names what it answers; a like is a text; a file is what the chat list would call it.
        Fake kinds = new Fake();
        flow = drawing(kinds, now);
        check(flow.submitReply("100", "m7", "yes") && "m7".equals(flow.waiting(NOTHING).get(0).reply)
                && flow.waiting(NOTHING).get(0).thing == null, "reply");
        Object[][] files = {
            { file("image/jpeg", false, false, ""), NativeSendFlow.Thing.PHOTO, "" },
            { file("video/mp4", false, false, "look"), NativeSendFlow.Thing.VIDEO, "look" },
            { file("audio/mp4", false, true, ""), NativeSendFlow.Thing.VOICE, "" },
            { file("audio/mpeg", false, false, ""), NativeSendFlow.Thing.AUDIO, "" },
            { file("application/pdf", false, false, ""), NativeSendFlow.Thing.FILE, "" },
            { file("image/webp", true, false, ""), NativeSendFlow.Thing.STICKER, "" },
        };
        long next = 1;
        for (Object[] wanted : files) {
            kinds.outcomes.put(next++, out("unconfirmed", null, 0));
            flow.refresh();
            check(flow.submitFile("100", (NativeSendFlow.File) wanted[0]), "file");
            List<NativeSendFlow.Waiting> all = flow.waiting(NOTHING);
            NativeSendFlow.Waiting row = all.get(all.size() - 1);
            check(row.thing == wanted[1] && row.words.equals(wanted[2]) && flow.line().isEmpty(),
                    "a file's row: " + row.thing);
        }
        kinds.outcomes.put(next, out("unconfirmed", null, 0));
        flow.refresh();
        kinds.kind = Kind.PLAIN;
        flow.open("100");
        kinds.answerCheck();
        check(flow.submitSticker("100", "100", "s", 5)
                && flow.waiting(NOTHING).stream().anyMatch(row -> row.thing == NativeSendFlow.Thing.STICKER), "a sticker from the tray");

        // Rows of chats left before their saved message was read do not pile up.
        Fake many = new Fake();
        flow = drawing(many, now);
        for (int i = 1; i <= 20; i++) {
            check(flow.submit("m" + i), "pressed");
            many.outcomes.put((long) i, out("confirmed", null, 0));
            flow.refresh();
        }
        List<NativeSendFlow.Waiting> kept = flow.waiting(NOTHING);
        check(kept.size() == 16 && kept.get(0).words.equals("m5"), "the oldest go first");
    }

    /** A file held on disk of a stated length, sparse, so that none of it is written. */
    private static MediaData onDisk(long length) {
        try {
            java.io.File file = java.io.File.createTempFile("send-flow", "");
            try (java.io.RandomAccessFile open = new java.io.RandomAccessFile(file, "rw")) { open.setLength(length); }
            return MediaData.take(file);
        } catch (java.io.IOException failed) { throw new AssertionError(failed); }
    }

    private static boolean submits(Kind kind, String mime, long length) {
        Fake fake = new Fake();
        fake.kind = kind;
        NativeSendFlow flow = ready(fake, new int[1]);
        MediaData data = onDisk(length);
        boolean sent = flow.submitFile("100", new NativeSendFlow.File("name", mime, data, 0, 0, new byte[0]));
        check(fake.files.size() == (sent ? 1 : 0), "a refused file reaches no session");
        data.release();
        return sent;
    }

    /** Files sent from disk: each route's own limit, and only the kinds that can be. */
    private static void largeFiles() {
        check(submits(Kind.ENCRYPTED, "video/mp4", LargeAttachment.ENCRYPTED), "encrypted takes 100 MB");
        check(!submits(Kind.ENCRYPTED, "video/mp4", LargeAttachment.ENCRYPTED + 1), "and no byte more");
        check(submits(Kind.PLAIN, "application/pdf", LargeAttachment.PLAIN), "plain takes 25 MB");
        check(!submits(Kind.PLAIN, "application/pdf", LargeAttachment.PLAIN + 1), "and no byte more there");
        check(submits(Kind.ENCRYPTED, "application/pdf", LargeAttachment.PLAIN + 1), "the limit is the route's");
        check(!submits(Kind.ENCRYPTED, "image/jpeg", AttachmentInput.LIMIT + 1L), "a picture stays in memory");
        MediaData data = onDisk(AttachmentInput.LIMIT + 1L);
        NativeSendFlow.File file = new NativeSendFlow.File("name", "video/mp4", data, 3, 4, new byte[0]);
        NativeSendFlow.File captioned = file.withCaption("words");
        check(captioned.large == data && captioned.width == 3 && captioned.height == 4 && captioned.bytes.length == 0,
                "a caption keeps what is sent");
        Fake fake = new Fake();
        NativeSendFlow flow = ready(fake, new int[1]);
        check(flow.submitFile("100", captioned) && fake.sent.size() == 1,
                "one file, one request");
        fake.outcomes.put(1L, out("unconfirmed", "timed_out", 0));
        flow.refresh();
        check(flow.unknown() && flow.takeRestore() == null && fake.sent.size() == 1, "nothing is sent again");
        data.release();
    }

    /** A held quick reaction: plain chats only, the open chat only, three sizes, one request. */
    private static void heldQuickReaction() {
        for (Kind kind : Kind.values()) {
            Fake fake = new Fake();
            fake.kind = kind;
            NativeSendFlow flow = new NativeSendFlow(fake, null);
            flow.open("100");
            fake.answerCheck();
            boolean took = flow.submitLarge("100", "\uD83D\uDC4D", 2);
            check(took == (kind == Kind.PLAIN) && fake.sent.size() == (took ? 1 : 0), "only a plain chat " + kind);
            if (took) {
                check(fake.sent.get(0).equals("100|large|2|\uD83D\uDC4D"), "the size and the symbol");
                // The row on its way carries the size, so it is drawn at the saved message's size from the start.
                check(flow.waiting(NOTHING).size() == 1 && flow.waiting(NOTHING).get(0).heldSize == 2,
                        "the row on its way has the held size");
                fake.outcomes.put(1L, out("confirmed", null, 0));
                flow.refresh();
                check(flow.waiting(NOTHING).size() == 1 && flow.waiting(NOTHING).get(0).confirmed()
                        && flow.waiting(NOTHING).get(0).heldSize == 2, "confirming keeps the size");
            }
        }
        Fake fake = new Fake();
        fake.kind = Kind.PLAIN;
        NativeSendFlow flow = new NativeSendFlow(fake, null);
        flow.open("100");
        fake.answerCheck();
        for (int size : new int[] {0, -1, 4})
            check(!flow.submitLarge("100", "\uD83D\uDC4D", size), "not a size " + size);
        check(!flow.submitLarge("200", "\uD83D\uDC4D", 1) && !flow.submitLarge("100", "", 1)
                && !flow.submitLarge("100", null, 1), "another chat or no symbol");
        fake.allowed = false;
        check(!flow.submitLarge("100", "\uD83D\uDC4D", 1) && fake.sent.isEmpty(), "sending off");
        fake.allowed = true;
        fake.refuse = true;
        check(!flow.submitLarge("100", "\uD83D\uDC4D", 1) && flow.line().startsWith("Not sent."), "refused");
    }

    /** Each held size waits as that size, an ordinary send of the same symbol as none, and confirming keeps it. */
    private static void heldSizeWaits() {
        Fake fake = new Fake();
        fake.kind = Kind.PLAIN;
        NativeSendFlow flow = new NativeSendFlow(fake, null);
        flow.open("100");
        fake.answerCheck();
        check(flow.submit("\uD83D\uDC4D") && flow.waiting(NOTHING).get(0).heldSize == 0,
                "an ordinary send of the same symbol has no size");
        fake.outcomes.put(1L, out("confirmed", null, 0));
        flow.refresh();
        for (int size = 1; size <= HoldToSize.LARGEST; size++) {
            check(flow.submitLarge("100", "\uD83D\uDC4D", size), "size " + size + " sent");
            List<NativeSendFlow.Waiting> rows = flow.waiting(NOTHING);
            check(rows.get(rows.size() - 1).heldSize == size && rows.get(rows.size() - 1).words.equals("\uD83D\uDC4D"),
                    "size " + size + " waits as size " + size);
            fake.outcomes.put((long) size + 1, out("confirmed", null, 0));
            flow.refresh();
            rows = flow.waiting(NOTHING);
            check(rows.get(rows.size() - 1).heldSize == size && rows.get(rows.size() - 1).confirmed(),
                    "size " + size + " kept when confirmed");
            check(rows.get(0).heldSize == 0, "the ordinary row is still no size");
        }
    }

    public static void main(String[] args) {
        waits(); goesAgain(); givesUp(); restores(); keepsNothing(); reasons(); savedText();
        largeFiles();
        heldSizeWaits();
        int[] redraws = { 0 };
        severalAtOnce();
        waitingRows();
        location();
        heldQuickReaction();

        // Off, or a read-only chat: no bar and nothing is asked twice.
        Fake off = new Fake();
        off.allowed = false;
        NativeSendFlow hidden = new NativeSendFlow(off, null);
        hidden.open("100");
        check(!hidden.visible() && off.pendingChecks.isEmpty(), "sending off: no bar and no inbox read");
        Fake group = new Fake();
        group.kind = Kind.READ_ONLY;
        hidden = new NativeSendFlow(group, null);
        hidden.open("100");
        group.answerCheck();
        check(!hidden.visible() && !hidden.canSend() && !hidden.submit("hi") && group.sent.isEmpty(), "not one-to-one");
        check(!new NativeSendFlow(null, null).canSend(), "no sender, no bar");

        // A late answer for a thread that is no longer open does nothing.
        Fake late = new Fake();
        NativeSendFlow flow = new NativeSendFlow(late, null);
        flow.open("100");
        flow.open("200");
        late.answerCheck();
        check(!flow.visible(), "the first answer is stale");
        late.kind = Kind.PLAIN;
        late.answerCheck();
        check(flow.visible() && flow.kind() == Kind.PLAIN, "the second answer counts");
        check(flow.submit("plain") && late.sentKind == Kind.PLAIN && late.sent.get(0).equals("200|plain"),
                "the displayed kind selects the send path");
        flow.close();
        check(!flow.visible(), "closed");

        // One press, one request.
        Fake fake = new Fake();
        flow = ready(fake, redraws);
        check(!flow.submit("") && !flow.submit("   ") && fake.sent.isEmpty(), "blank text is not sent");
        check(flow.submit("hello"), "pressed");
        check(fake.sent.size() == 1 && fake.sentKind == Kind.ENCRYPTED && fake.sent.get(0).equals("100|hello"), "one encrypted request");
        check(flow.sending() && flow.canSend() && flow.line().equals("Sending…"), "sending, and free for the next");
        flow.refresh();
        check(flow.sending() && fake.sent.size() == 1, "no news changes nothing and sends nothing");
        fake.outcomes.put(1L, out("sending", null, 0));
        flow.refresh();
        check(flow.sending() && flow.line().equals("Sending…"), "sending");
        fake.outcomes.put(1L, out("confirmed", null, 0));
        flow.refresh();
        check(!flow.sending() && flow.canSend() && flow.line().equals("Sent") && flow.takeRestore() == null, "confirmed");
        for (int i = 0; i < 5; i++) flow.refresh();
        check(fake.sent.size() == 1, "refreshing never sends");

        // Rejected: the server answered no, so nobody got it and the text is given back.
        fake = new Fake();
        flow = ready(fake, redraws);
        flow.submit("a");
        fake.outcomes.put(1L, out("rejected", null, 479));
        flow.refresh();
        check(flow.line().equals("Not delivered (Messenger refused it, code 479)") && "a".equals(flow.takeRestore()) && !flow.unknown(), "rejected");

        // Unconfirmed: nobody knows. The line says so, no text comes back, nothing is resent.
        fake = new Fake();
        flow = ready(fake, redraws);
        flow.submit("b");
        fake.outcomes.put(1L, out("unconfirmed", "timed_out", 0));
        flow.refresh();
        check(flow.line().equals("Not confirmed — check your phone") && flow.unknown() && flow.takeRestore() == null, "unconfirmed");
        for (int i = 0; i < 5; i++) flow.refresh();
        check(fake.sent.size() == 1 && flow.canSend(), "an unconfirmed request is never repeated");

        // Not sent: nothing left the phone, so the text is handed back once, for a manual send.
        fake = new Fake();
        flow = ready(fake, redraws);
        flow.submit("c");
        fake.outcomes.put(1L, out("not_sent", "identity_changed", 9));
        flow.refresh();
        check(flow.line().startsWith("Not delivered (a device's security key changed"), "not sent says why");
        check("c".equals(flow.takeRestore()) && flow.takeRestore() == null, "text back exactly once");
        check(fake.sent.size() == 1, "not sent is not resent either");

        // A failed encrypted request must not put its text in a plain composer, even for the same ID.
        fake = new Fake();
        flow = ready(fake, redraws);
        flow.submit("private");
        flow.open("100");
        fake.kind = Kind.PLAIN;
        fake.answerCheck();
        fake.outcomes.put(1L, out("not_sent", "not_connected", 0));
        flow.refresh();
        check(flow.takeRestore() == null && flow.kind() == Kind.PLAIN, "never restore across send paths");

        // Refused by the session: nothing queued, text kept in the box, bar usable again.
        fake = new Fake();
        flow = ready(fake, redraws);
        fake.refuse = true;
        check(!flow.submit("d") && fake.sent.isEmpty() && flow.canSend() && flow.line().startsWith("Not sent."), "refused");
        check("d".equals(flow.takeRestore()), "refused text restored");

        // The session ended without a word about the request: not confirmed, never delivered by a guess.
        fake = new Fake();
        flow = ready(fake, redraws);
        flow.submit("e");
        flow.refresh();
        check(flow.sending(), "still waiting while the session is up");
        fake.live = false;
        flow.refresh();
        check(!flow.sending() && flow.line().equals("Not confirmed — check your phone") && flow.unknown(), "session gone");
        check(fake.sent.size() == 1, "one request only");

        // Leaving the chat and coming back keeps following the request in flight, and shows its outcome there only.
        fake = new Fake();
        flow = ready(fake, redraws);
        flow.submit("f");
        flow.close();
        flow.open("100");
        fake.answerCheck();
        check(flow.sending() && flow.canSend() && flow.line().equals("Sending…"), "still followed after coming back");
        flow.close();
        flow.open("200");
        fake.answerCheck();
        check(flow.canSend() && flow.line().isEmpty(), "another chat shows nothing of it and need not wait");
        fake.outcomes.put(1L, out("confirmed", null, 0));
        flow.refresh();
        check(flow.canSend() && flow.line().isEmpty(), "the outcome belongs to the other chat's line");
        flow.close();
        flow.open("100");
        fake.answerCheck();
        check(flow.line().equals("Sent"), "its own chat shows Sent");

        // Switched off while a request waits: the bar goes away at the next open; nothing is sent.
        fake = new Fake();
        flow = ready(fake, redraws);
        fake.allowed = false;
        check(!flow.submit("g") && fake.sent.isEmpty(), "off means no send");

        // A picker result belongs only to the chat it was opened in, with sending still enabled.
        NativeSendFlow.File file = new NativeSendFlow.File("pic.webp","image/webp",new byte[]{1},true,1,1,new byte[0]);
        fake = new Fake();
        flow = ready(fake,redraws);
        check(!flow.submitFile("200",file) && fake.sent.isEmpty(), "never attach to another chat");
        fake.allowed = false;
        check(!flow.submitFile("100",file) && fake.sent.isEmpty(), "switch rechecked on confirmation");
        fake.allowed = true;
        check(flow.submitFile("100",file) && fake.sent.size() == 1, "one request");
        fake.outcomes.put(1L,out("unconfirmed","timed_out",0));
        flow.refresh();
        check(flow.unknown() && flow.takeRestore() == null && fake.sent.size() == 1, "no automatic attachment retry");
        fake.kind = Kind.PLAIN;
        flow.open("100");
        fake.answerCheck();
        check(flow.submitFile("100",file) && fake.sent.size()==2 && fake.sentKind == Kind.PLAIN, "plain WebP routes to the plain session");
        fake.outcomes.put(2L,out("confirmed",null,0));
        flow.refresh();
        check(flow.submitFile("100",new NativeSendFlow.File("raw.gif","image/gif",new byte[]{1},false,2,2,new byte[0])),
                "plain uploads keep the original GIF");
        fake.outcomes.put(3L,out("sending",null,0));
        fake.live = false;
        flow.refresh();
        check(flow.unknown() && !flow.sending(), "a stale sending status cannot lock the composer after disconnect");

        // A converted GIF goes up as an MP4 with the explicit flag; a raw GIF or a mismatched flag never does.
        NativeSendFlow.File loop = new NativeSendFlow.File("loop.mp4","video/mp4",new byte[]{1},false,true,2,2,new byte[0]);
        fake = new Fake();
        flow = ready(fake,redraws);
        check(flow.submitFile("100",loop) && fake.sent.size() == 1, "a converted GIF is queued");
        check(fake.files.size() == 1 && fake.files.get(0).gif && "video/mp4".equals(fake.files.get(0).mime), "flag and mime reach the session");
        fake = new Fake();
        flow = ready(fake,redraws);
        check(!flow.submitFile("100",new NativeSendFlow.File("raw.gif","image/gif",new byte[]{1},false,true,2,2,new byte[0]))
                && !flow.submitFile("100",new NativeSendFlow.File("raw.gif","image/gif",new byte[]{1},false,2,2,new byte[0]))
                && !flow.submitFile("100",new NativeSendFlow.File("x.png","image/png",new byte[]{1},false,true,2,2,new byte[0]))
                && !flow.submitFile("100",new NativeSendFlow.File("s.mp4","video/mp4",new byte[]{1},true,true,2,2,new byte[0]))
                && fake.sent.isEmpty(), "raw GIF bytes and inconsistent flags are refused");
        check(!new NativeSendFlow.File("pic.webp","image/webp",new byte[]{1},true,1,1,new byte[0]).gif, "the old constructor never sets the flag");
        // A GIF picked from the GIF search is shaped like any picked GIF, and with sending off none goes out.
        NativeSendFlow.File giphy = new NativeSendFlow.File("giphy.gif","image/gif",new byte[]{1},false,2,2,new byte[0]);
        fake = new Fake();
        flow = ready(fake,redraws);
        fake.allowed = false;
        check(!flow.submitFile("100",loop) && !flow.submitFile("100",giphy) && fake.sent.isEmpty(),
                "no picked GIF is accepted while sending is off, encrypted or not");
        fake.allowed = true;
        check(flow.submitFile("100",loop) && fake.files.size() == 1 && fake.files.get(0).gif, "and one is, once it is on");
        fake = new Fake();
        fake.kind = Kind.PLAIN;
        flow = ready(fake,redraws);
        fake.allowed = false;
        check(!flow.submitFile("100",giphy) && fake.sent.isEmpty(), "a plain chat's GIF waits for sending too");
        fake.allowed = true;
        check(flow.submitFile("100",giphy) && fake.sentKind == Kind.PLAIN && "image/gif".equals(fake.files.get(0).mime)
                && !fake.files.get(0).gif, "a plain chat takes the GIF as it is, with no looping flag");
        // Reactions follow the text rules: one press, one request, only for an allowed encrypted chat.
        Fake react = new Fake();
        NativeSendFlow reacting = ready(react, redraws);
        check(reacting.canReact("100") && !reacting.canReact("200"), "a reaction targets the open chat only");
        check(reacting.submitReaction("100", "m1", "\uD83D\uDC4D") && react.sent.get(0).equals("100|react|m1|\uD83D\uDC4D"), "one reaction, one request");
        check(reacting.canReact("100") && react.sent.size() == 1, "the next need not wait for its answer");
        check(!reacting.submitReaction("100", "m1", "\uD83D\uDE02") && react.sent.size() == 1, "another tap on that message is the same tap");
        react.outcomes.put(1L, out("unconfirmed", "timed_out", 0));
        reacting.refresh();
        check(reacting.unknown() && reacting.line().startsWith("Not confirmed"), "an unknown outcome is shown as such");
        check(!reacting.submitReaction("100", "m1", "\uD83D\uDC4D") || react.sent.size() == 2, "a new reaction is a new, deliberate request");
        Fake removing = new Fake();
        NativeSendFlow removal = ready(removing, redraws);
        check(removal.submitReaction("100", "m1", "") && removing.sent.get(0).equals("100|react|m1|"), "an empty emoji removes");
        check(!removal.submitReaction("100", "", "x") && !removal.submitReaction("100", null, "x") && !removal.submitReaction("100", "m1", null), "bad input hands nothing over");
        Fake refused = new Fake();
        refused.refuse = true;
        NativeSendFlow refusedFlow = ready(refused, redraws);
        check(!refusedFlow.submitReaction("100", "m1", "x") && refused.sent.isEmpty() && refusedFlow.line().startsWith("Not sent")
                && refusedFlow.takeRestore() == null && refusedFlow.canSend(), "a refusal sends nothing, restores no text and can be tried by hand");
        Fake plain = new Fake();
        plain.kind = Kind.PLAIN;
        NativeSendFlow plainFlow = ready(plain, redraws);
        check(plainFlow.canReact("100") && plainFlow.submitReaction("100", "m1", "👍") && plain.sentKind == Kind.PLAIN, "reaction follows the checked plain route");
        check(!plainFlow.submitReaction("100", "m1", "") && plain.sent.size()==1, "one reaction to a message in flight");
        plain.outcomes.put(1L,out("confirmed",null,0));
        plainFlow.refresh();
        check(plainFlow.submitReaction("100","m1","") && plain.sent.get(1).endsWith("|"), "plain removal");
        Fake switchedOff = new Fake();
        NativeSendFlow offFlow = ready(switchedOff, redraws);
        switchedOff.allowed = false;
        check(!offFlow.canReact("100") && !offFlow.submitReaction("100", "m1", "x") && switchedOff.sent.isEmpty(), "reactions need the switch on, like text");
        // Edits and unsends follow the same rules: one press, one request, only for an allowed encrypted chat.
        Fake modifying = new Fake();
        NativeSendFlow editFlow = ready(modifying, redraws);
        check(editFlow.canModify("100") && !editFlow.canModify("200"), "an edit targets the open chat only");
        check(editFlow.submitEdit("100", "m1", "fixed") && modifying.sent.get(0).equals("100|edit|m1|fixed"), "one edit, one request");
        check(editFlow.canModify("100") && modifying.sent.size() == 1, "the next need not wait for its answer");
        Fake badEdit = new Fake();
        NativeSendFlow badEditFlow = ready(badEdit, redraws);
        check(!badEditFlow.submitEdit("100", "", "x") && !badEditFlow.submitEdit("100", null, "x")
                && !badEditFlow.submitEdit("100", "m1", "") && !badEditFlow.submitEdit("100", "m1", "   ") && badEdit.sent.isEmpty(),
                "an edit needs a target and real text");
        Fake unsending = new Fake();
        NativeSendFlow unsendFlow = ready(unsending, redraws);
        check(unsendFlow.submitUnsend("100", "m1") && unsending.sent.get(0).equals("100|unsend|m1"), "one unsend, one request");
        Fake badUnsend = new Fake();
        NativeSendFlow badUnsendFlow = ready(badUnsend, redraws);
        check(!badUnsendFlow.submitUnsend("100", "") && !badUnsendFlow.submitUnsend("100", null) && badUnsend.sent.isEmpty(),
                "an unsend needs a target");
        Fake editRefused = new Fake();
        editRefused.refuse = true;
        NativeSendFlow editRefusedFlow = ready(editRefused, redraws);
        check(!editRefusedFlow.submitEdit("100", "m1", "x") && editRefused.sent.isEmpty() && editRefusedFlow.line().startsWith("Not sent")
                && editRefusedFlow.canSend(), "a refusal sends nothing and can be tried by hand");
        Fake editPlain = new Fake();
        editPlain.kind = Kind.PLAIN;
        NativeSendFlow editPlainFlow = ready(editPlain, redraws);
        check(editPlainFlow.canModify("100") && editPlainFlow.submitEdit("100", "m1", "x") && editPlain.sentKind==Kind.PLAIN,
                "a plain edit goes over its checked route");
        editPlain.outcomes.put(1L,out("confirmed",null,0));
        editPlainFlow.refresh();
        check(editPlainFlow.submitUnsend("100","m1") && editPlain.sentKind==Kind.PLAIN && editPlain.sent.size()==2,
                "a plain unsend is a separate action");
        Fake editOff = new Fake();
        NativeSendFlow editOffFlow = ready(editOff, redraws);
        editOff.allowed = false;
        check(!editOffFlow.canModify("100") && !editOffFlow.submitEdit("100", "m1", "x") && !editOffFlow.submitUnsend("100", "m1")
                && editOff.sent.isEmpty(), "edits and unsends need the switch on, like text");
        check(NativeE2eeText.sendState("not_sent", "unknown_message", 107).contains("not saved"), "unknown message text");
        check(NativeE2eeText.sendState("not_sent", "not_your_message", 108).contains("not your message"), "not-your-message text");

        for (Kind route : new Kind[] {Kind.PLAIN, Kind.ENCRYPTED}) {
            Fake quoting = new Fake();
            quoting.kind = route;
            NativeSendFlow quoteFlow = ready(quoting,redraws);
            check(!quoteFlow.submitReply("200","m","hi") && !quoteFlow.submitReply("100","","hi")
                    && !quoteFlow.submitReply("100","m","  ") && quoting.sent.isEmpty(),"reply requires open thread, target and text");
            quoting.allowed = false;
            check(!quoteFlow.submitReply("100","m","hi"),"switch gates replies");
            quoting.allowed = true;
            check(quoteFlow.submitReply("100","m","hi") && quoting.sentKind == route, "one reply on the checked route");
            quoting.outcomes.put(1L,out("unconfirmed","timed_out",0));
            quoteFlow.refresh();
            check(quoteFlow.unknown() && quoteFlow.takeRestore()==null && quoting.sent.size()==1,"uncertain reply is never retried");
        }

        Fake catalog = new Fake();
        NativeSendFlow stickers = ready(catalog,redraws);
        check(!stickers.submitSticker("100","200","m",123),"a catalog ID never goes over the encrypted route");
        stickers.open("100");
        catalog.kind = Kind.PLAIN;
        catalog.answerCheck();
        check(!stickers.submitSticker("300","200","m",123) && !stickers.submitSticker("100","200","m",0), "validate destination and sticker ID");
        check(stickers.submitSticker("100","200","m",123) && catalog.sent.get(0).equals("100|catalog|200|m|123") && catalog.files.isEmpty(), "one catalog task with no file upload");
        Object still = new Object();
        stickers.showSent(still);
        java.util.List<NativeSendFlow.Waiting> onTheWay = stickers.waiting(name -> false);
        check(onTheWay.get(onTheWay.size() - 1).picture == still, "a sticker on its way shows itself");
        // Requests of the fake are numbered in the order they are sent.
        catalog.outcomes.put(1L, out("confirmed", null, 0));
        stickers.refresh();
        catalog.savedAs.put("1:1", "kept");
        java.util.Map<String, Object> passed = new HashMap<>();
        stickers.waiting(name -> name.equals("other"), passed::put);
        check(passed.isEmpty(), "its picture stays with it until the saved message is there");
        check(stickers.waiting(name -> name.equals("kept"), passed::put).isEmpty() && passed.get("kept") == still,
                "and is then handed to that message");

        Fake shelf = new Fake();
        NativeSendFlow picked = ready(shelf, redraws);
        check(!picked.submitListedSticker("100", 77), "a listed sticker never goes over the encrypted route");
        picked.open("100");
        shelf.kind = Kind.PLAIN;
        shelf.answerCheck();
        check(!picked.submitListedSticker("300", 77) && !picked.submitListedSticker("100", 0) && shelf.sent.isEmpty(),
                "validate its destination and ID");
        shelf.allowed = false;
        check(!picked.submitListedSticker("100", 77), "the send switch gates it");
        shelf.allowed = true;
        check(picked.submitListedSticker("100", 77)
                && shelf.sent.size() == 1 && shelf.sent.get(0).equals("100|listed|77"), "one tap, one send");

        Fake writing = new Fake();
        NativeSendFlow typing = ready(writing, redraws);
        typing.inputChanged(true,0);
        typing.inputChanged(true,3000);
        typing.inputChanged(true,4999);
        check(writing.typing.size()==1 && writing.typing.get(0).equals("100|ENCRYPTED|true"),"composing throttled");
        typing.inputChanged(true,5000);
        typing.expireTyping(8999);
        check(writing.typing.size()==2,"typing refresh allowed at five seconds");
        typing.expireTyping(9000);
        typing.expireTyping(10000);
        check(writing.typing.size()==3 && writing.typing.get(2).endsWith("|false"),"idle sends one pause");
        typing.inputChanged(true,12000);
        typing.inputChanged(false,12100);
        check(writing.typing.size()==5 && writing.typing.get(4).endsWith("|false"),"clear pauses");
        typing.inputChanged(true,13000);
        typing.submit("sample");
        check(writing.typing.size()==7 && writing.typing.get(6).endsWith("|false"),"submit pauses");
        typing.inputChanged(true,15000);
        typing.close();
        typing.inputChanged(true,18000);
        check(writing.typing.size()==9 && writing.typing.get(8).endsWith("|false"),"leave pauses and closed bars cannot start");
        writing.allowed=false;
        typing.open("100");
        typing.inputChanged(true,21000);
        check(writing.typing.size()==9,"off means no typing");

        // Texts for the status screen.
        check(NativeE2eeText.sendState("queued", null, 0).equals("Sending…"), "queued");
        check(NativeE2eeText.sendState("unknown_state", null, 0).equals("Not confirmed — check your phone"), "unknown states are never a success");
        check(NativeE2eeText.sendState("not_sent", "storage", 12).contains("could not save"), "storage");
        check(NativeE2eeText.sendState("not_sent", "not_connected", 105).contains("not connected"), "not connected");
        check(NativeE2eeText.sendState("not_sent", "weird", 1).equals("Not delivered (weird)"), "unknown reasons are shown");
        check(NativeE2eeText.sendIsFinal("confirmed") && NativeE2eeText.sendIsFinal("unconfirmed") && !NativeE2eeText.sendIsFinal("queued")
                && !NativeE2eeText.sendIsFinal("sending") && !NativeE2eeText.sendIsFinal("nonsense"), "final states");
        check(NativeE2eeText.sendNotSent("not_sent") && !NativeE2eeText.sendNotSent("unconfirmed") && !NativeE2eeText.sendNotSent("rejected"),
                "only not_sent proves nothing left");

        System.out.println("NativeSendFlowTest ok (" + checks + " checks)");
    }
}
