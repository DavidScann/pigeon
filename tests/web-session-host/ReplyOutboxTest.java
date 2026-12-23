package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collection;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.function.Consumer;
import org.messengpui.nativeapp.NativeSendFlow.Kind;
import org.messengpui.nativeapp.ReplyOutbox.Result;

/** A reply typed in a notification: at most one send. Synthetic IDs and text only. */
public final class ReplyOutboxTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    /** The preference file: it outlives an outbox, as it outlives a process. */
    private static final class Disk implements ReplyLedger.Store {
        final Map<String,String> values = new HashMap<>();
        boolean full;
        @Override public Map<String,String> read() { return new HashMap<>(values); }
        @Override public boolean write(String key, String value, Collection<String> remove) {
            if (full) return false;
            values.keySet().removeAll(remove);
            values.put(key, value);
            return true;
        }
    }

    private static final class Session implements NativeSendFlow.Sender {
        final Disk disk;
        boolean allowed = true, online = true, live = true, refuse, explode;
        Kind kind = Kind.PLAIN;
        final List<String> sent = new ArrayList<>();
        /** How many claims were on disk at each send. */
        final List<Integer> claimed = new ArrayList<>();
        final Map<Long,NativeSendFlow.Outcome> outcomes = new HashMap<>();
        long next = 1;

        Session(Disk disk) { this.disk = disk; }
        @Override public boolean allowed() { return allowed; }
        @Override public boolean online(Kind asked) { return online; }
        @Override public void checkThread(String thread, Consumer<Kind> done) { done.accept(kind); }
        @Override public long send(String thread, Kind route, String text) {
            if (explode) throw new IllegalStateException();
            if (refuse) return 0;
            claimed.add(disk.values.size());
            sent.add(route + "|" + thread + "|" + text);
            return next++;
        }
        boolean noReactions, explodeReacting;
        final List<String> reacted = new ArrayList<>();
        @Override public long react(String thread, Kind route, String message, String emoji) {
            if (explodeReacting) throw new IllegalStateException();
            if (noReactions) return 0;
            reacted.add(route + "|" + thread + "|" + message + "|" + emoji);
            return next++;
        }
        @Override public NativeSendFlow.Outcome outcome(long request) { return outcomes.get(request); }
        @Override public boolean live() { return live; }

        void answer(long request, String state) {
            outcomes.put(request, new NativeSendFlow.Outcome(state, null, 0));
        }
    }

    private static final class Phone implements ReplyOutbox.Port {
        final Disk disk;
        Session session;
        boolean previews = true, unlocked = true, left, appLock;
        long clock;
        final List<String> shown = new ArrayList<>();
        final Set<String> running = new HashSet<>();
        /** The chat's saved draft, or null when it cannot be changed. */
        String draft;
        int repeats;

        Phone(Disk disk) {
            this.disk = disk;
            session = new Session(disk);
        }
        ReplyOutbox outbox() { return new ReplyOutbox(new ReplyLedger(disk), this, running); }
        @Override public NativeSendFlow.Sender sender(String account) { return session; }
        @Override public boolean previews(String account) { return previews; }
        @Override public boolean protectedNow() { return unlocked; }
        @Override public boolean appLock() { return appLock; }
        @Override public boolean leftGroup(String account, String thread) { return left; }
        @Override public boolean draft(String account, String thread, String from, String to) {
            if (!from.equals(draft)) return false;
            draft = to;
            return true;
        }
        @Override public void show(String account, String thread, String token, Result result, String text) {
            shown.add(thread + "|" + result + "|" + text);
        }
        @Override public void repeated(String account, String thread) { repeats++; }
        @Override public long now() { return clock; }
        String last() { return shown.get(shown.size()-1); }
    }

    public static void main(String[] args) {
        oneSend();
        outcomes();
        refusals();
        drafts();
        likes();
        availability();
        restart();
        ledger();
        System.out.println("ReplyOutboxTest passed " + checks + " checks");
    }

    private static void oneSend() {
        Disk disk = new Disk();
        Phone phone = new Phone(disk);
        ReplyOutbox outbox = phone.outbox();
        outbox.submit("one", "7", "42", "hello");
        check(phone.session.sent.equals(java.util.Arrays.asList("PLAIN|42|hello")), "sent over the plain route");
        check(phone.session.claimed.equals(java.util.Arrays.asList(1)), "the claim is on disk before the send");
        check(phone.shown.equals(java.util.Arrays.asList("42|SENDING|hello")) && outbox.busy(), "sending is shown");
        outbox.submit("one", "7", "42", "hello");
        outbox.submit("one", "7", "42", "hello");
        check(phone.session.sent.size() == 1 && phone.repeats == 2 && phone.shown.size() == 1,
                "a repeated broadcast sends nothing and reports nothing new");
        outbox.submit("two", "7", "42", "again");
        check(phone.session.sent.size() == 1 && phone.last().equals("42|FAILED|again"), "one reply at a time per chat");
        outbox.submit("three", "7", "43", "other chat");
        check(phone.session.sent.size() == 2, "another chat is not held up");
        phone.session.answer(1, "confirmed");
        outbox.tick();
        check(phone.last().equals("42|SENT|hello") && outbox.busy(), "confirmed, the other still waits");
        phone.session.answer(2, "confirmed");
        outbox.tick();
        check(phone.last().equals("43|SENT|other chat") && !outbox.busy() && phone.running.isEmpty(), "both done");
        outbox.submit("one", "7", "42", "hello");
        check(phone.session.sent.size() == 2, "a claim is kept after its outcome");
        phone.outbox().submit("one", "7", "42", "hello");
        check(phone.session.sent.size() == 2, "and after a restart");
    }

    /** Sends one reply and lets the session say what happened. */
    private static String ending(String state, boolean sessionEnds, long wait, boolean abandon) {
        Phone phone = new Phone(new Disk());
        ReplyOutbox outbox = phone.outbox();
        outbox.submit("t", "7", "42", "words");
        outbox.tick();
        check(outbox.busy() && phone.shown.size() == 1, "nothing is claimed before an answer");
        if (state != null) phone.session.answer(1, state);
        if (sessionEnds) phone.session.live = false;
        phone.clock += wait;
        if (abandon) outbox.abandon(); else outbox.tick();
        String result = phone.last();
        if (!outbox.busy()) {
            for (int i = 0; i < 3; i++) { phone.clock += ReplyOutbox.WAIT_MS; outbox.tick(); }
            outbox.submit("t", "7", "42", "words");
        }
        check(phone.session.sent.size() == 1, "never sent again: " + state);
        return result;
    }

    private static void outcomes() {
        check(ending("confirmed", false, 0, false).equals("42|SENT|words"), "confirmed");
        check(ending("rejected", false, 0, false).equals("42|FAILED|words"), "refused by the server");
        check(ending("not_sent", false, 0, false).equals("42|FAILED|words"), "never left");
        check(ending("unconfirmed", false, 0, false).equals("42|UNKNOWN|words"), "unconfirmed is unknown, not failed");
        check(ending("sending", false, ReplyOutbox.WAIT_MS - 1, false).equals("42|SENDING|words"), "still waiting");
        check(ending("sending", false, ReplyOutbox.WAIT_MS, false).equals("42|UNKNOWN|words"), "a timeout is unknown");
        check(ending(null, false, ReplyOutbox.WAIT_MS, false).equals("42|UNKNOWN|words"), "never listed is unknown");
        check(ending(null, true, 0, false).equals("42|UNKNOWN|words"), "session ended");
        check(ending("sending", false, 0, true).equals("42|UNKNOWN|words"), "service going away");
        check(ending("confirmed", false, 0, true).equals("42|SENT|words"), "an answer that arrived still counts");

        Phone phone = new Phone(new Disk());
        phone.session.explode = true;
        ReplyOutbox outbox = phone.outbox();
        outbox.submit("t", "7", "42", "words");
        check(phone.last().equals("42|UNKNOWN|words") && !outbox.busy(), "a broken hand-over is unknown");
        phone.session.explode = false;
        phone.session.refuse = true;
        outbox.submit("u", "7", "42", "words");
        check(phone.last().equals("42|FAILED|words") && !outbox.busy(), "a refused hand-over is a plain failure");
    }

    private interface Change { void apply(Phone phone); }

    /** True when the reply failed without anything being handed to the session. */
    private static boolean refused(String text, Change change) {
        Phone phone = new Phone(new Disk());
        change.apply(phone);
        ReplyOutbox outbox = phone.outbox();
        outbox.submit("t", "7", "42", text);
        boolean kept = phone.shown.equals(java.util.Arrays.asList("42|FAILED|" + text));
        return kept && (phone.session == null || phone.session.sent.isEmpty()) && !outbox.busy()
                && phone.running.isEmpty();
    }

    private static void refusals() {
        check(refused("x", p -> p.session = null), "no session, as after a process restart");
        check(refused("x", p -> p.session.allowed = false), "Allow sending off");
        check(refused("x", p -> p.previews = false), "previews hidden");
        check(refused("x", p -> p.unlocked = false), "locked without authentication");
        check(refused("x", p -> p.appLock = true), "app lock is on: a typed reply cannot pass it");
        check(refused("x", p -> p.left = true), "a group that was left");
        check(refused("x", p -> p.session.online = false), "not connected");
        check(refused("x", p -> p.disk.full = true), "the claim cannot be saved, so nothing is sent");
        for (Kind held : new Kind[]{Kind.READ_ONLY, Kind.REQUEST, Kind.SPAM, Kind.HIDDEN})
            check(refused("x", p -> p.session.kind = held), "route " + held);
        check(refused("  \n", p -> { }), "blank");

        StringBuilder limit = new StringBuilder();
        while (limit.length() < ReplyOutbox.MAX_BYTES / 2) limit.append('é');
        Phone phone = new Phone(new Disk());
        phone.session.kind = Kind.ENCRYPTED;
        phone.outbox().submit("t", "7", "42", limit.toString());
        check(phone.session.sent.size() == 1 && phone.session.sent.get(0).startsWith("ENCRYPTED|"),
                "the limit itself is sent, over the encrypted route");
        check(refused(limit.append('a').toString(), p -> { }), "one byte over the composer's limit");
    }

    /** What a reply that did not arrive leaves in the chat. */
    private static void drafts() {
        Phone phone = new Phone(new Disk());
        ReplyOutbox outbox = phone.outbox();
        phone.draft = "";
        phone.session.online = false;
        outbox.submit("a", "7", "42", "words");
        check(phone.last().equals("42|KEPT|words") && phone.draft.equals("words"), "kept as the draft");
        outbox.submit("b", "7", "42", "other");
        check(phone.last().equals("42|FAILED|other") && phone.draft.equals("words"), "an existing draft stays");
        phone.session.online = true;
        outbox.submit("c", "7", "42", "words");
        check(phone.draft.equals("words"), "the draft stays until the answer");
        phone.session.answer(1, "confirmed");
        outbox.tick();
        check(phone.last().equals("42|SENT|words") && phone.draft.isEmpty(), "words that arrived are no longer a draft");
        phone.draft = "unrelated";
        outbox.submit("d", "7", "42", "more");
        phone.session.answer(2, "confirmed");
        outbox.tick();
        check(phone.draft.equals("unrelated"), "another draft survives a sent reply");

        for (String state : new String[]{"rejected", "not_sent", "unconfirmed", null}) {
            Phone one = new Phone(new Disk());
            one.draft = "";
            ReplyOutbox replies = one.outbox();
            replies.submit("t", "7", "42", "words");
            if (state != null) one.session.answer(1, state);
            one.clock += ReplyOutbox.WAIT_MS;
            replies.tick();
            boolean sure = "rejected".equals(state) || "not_sent".equals(state);
            check(one.draft.equals(sure ? "words" : ""), "a reply that may have arrived is no draft: " + state);
        }
        Phone locked = new Phone(new Disk());
        locked.draft = "";
        locked.unlocked = false;
        locked.outbox().submit("t", "7", "42", "words");
        check(locked.draft.isEmpty(), "nobody writes a draft on a locked phone");
        locked.unlocked = true;
        locked.outbox().submit("u", "7", "42", " \n");
        check(locked.draft.isEmpty(), "blank is no draft");
        check(!Result.SENDING.notSent() && !Result.SENT.notSent() && !Result.UNKNOWN.notSent()
                && Result.FAILED.notSent() && Result.KEPT.notSent(), "what allows another Reply");
        check(Result.KEPT.ordinal() == 4 && Result.UNKNOWN.ordinal() == 3, "saved positions");
    }

    /** Like is one reaction or, where nothing was queued for it, one reply. Never both, never twice. */
    private static void likes() {
        Phone phone = new Phone(new Disk());
        ReplyOutbox outbox = phone.outbox();
        phone.draft = "";
        outbox.like("l", "7", "42", "mid.1", "+1");
        check(phone.session.reacted.equals(java.util.Arrays.asList("PLAIN|42|mid.1|+1"))
                && phone.session.sent.isEmpty() && outbox.busy(), "a reaction, and no reply with it");
        outbox.like("l", "7", "42", "mid.1", "+1");
        phone.clock += ReplyOutbox.WAIT_MS;
        outbox.tick();
        check(phone.session.reacted.size() == 1 && phone.session.sent.isEmpty() && !outbox.busy(),
                "unknown is not tried again, as a reaction or as text");
        check(phone.last().equals("42|UNKNOWN|+1"), "and is said to be unknown");

        for (String none : new String[] {null, ""}) {
            Phone bare = new Phone(new Disk());
            bare.outbox().like("l", "7", "42", none, "+1");
            check(bare.session.reacted.isEmpty() && bare.session.sent.equals(
                    java.util.Arrays.asList("PLAIN|42|+1")), "no message shown: the reply as before");
        }

        Phone refused = new Phone(new Disk());
        refused.session.noReactions = true;
        refused.outbox().like("l", "7", "42", "mid.1", "+1");
        check(refused.session.sent.equals(java.util.Arrays.asList("PLAIN|42|+1")),
                "nothing queued for the reaction: the reply, once");

        Phone broken = new Phone(new Disk());
        broken.session.explodeReacting = true;
        broken.outbox().like("l", "7", "42", "mid.1", "+1");
        check(broken.session.sent.isEmpty() && broken.last().equals("42|UNKNOWN|+1"),
                "it may have been handed over: no reply after it");

        Phone failed = new Phone(new Disk());
        ReplyOutbox refusedLater = failed.outbox();
        failed.draft = "";
        refusedLater.like("l", "7", "42", "mid.1", "+1");
        failed.session.answer(1, "rejected");
        refusedLater.tick();
        check(failed.last().equals("42|FAILED|+1") && "".equals(failed.draft) && failed.session.sent.isEmpty(),
                "a refused reaction is no draft");

        Phone kept = new Phone(new Disk());
        ReplyOutbox confirmed = kept.outbox();
        kept.draft = "+1";
        confirmed.like("l", "7", "42", "mid.1", "+1");
        kept.session.answer(1, "confirmed");
        confirmed.tick();
        check(kept.last().equals("42|SENT|+1") && "+1".equals(kept.draft), "nor does it empty one");

        Phone off = new Phone(new Disk());
        off.session.allowed = false;
        off.outbox().like("l", "7", "42", "mid.1", "+1");
        check(off.session.reacted.isEmpty() && off.session.sent.isEmpty(), "sending off");
    }

    private static void availability() {
        check(ReplyOutbox.offered(true, true, 34, true, Kind.PLAIN, true, false), "plain, locked, authenticated");
        check(ReplyOutbox.offered(true, true, 26, false, Kind.ENCRYPTED, true, false), "encrypted, unlocked");
        check(!ReplyOutbox.offered(true, true, 30, true, Kind.PLAIN, true, false), "locked before Android 12");
        check(ReplyOutbox.offered(true, true, 31, true, Kind.PLAIN, true, false), "Android 12 authenticates");
        check(!ReplyOutbox.offered(false, true, 34, false, Kind.PLAIN, true, false), "sending off");
        check(!ReplyOutbox.offered(true, false, 34, false, Kind.PLAIN, true, false), "previews hidden");
        check(!ReplyOutbox.offered(true, true, 34, false, Kind.PLAIN, false, false), "offline");
        check(!ReplyOutbox.offered(true, true, 34, false, Kind.PLAIN, true, true), "left");
        for (Kind kind : new Kind[]{Kind.READ_ONLY, Kind.REQUEST, Kind.SPAM, Kind.HIDDEN, null})
            check(!ReplyOutbox.offered(true, true, 34, false, kind, true, false), "route " + kind);
    }

    /** The process died between the claim and the answer. */
    private static void restart() {
        Disk disk = new Disk();
        Phone before = new Phone(disk);
        before.outbox().submit("lost", "7", "42", "words");
        ReplyLedger ledger = new ReplyLedger(disk);
        check(ledger.unfinished(before.running).isEmpty(), "still being sent by this process");
        Map<String,String> unfinished = ledger.unfinished(new HashSet<>());
        check(unfinished.size() == 1 && "42".equals(unfinished.get("lost")), "its outcome is unknown after a restart");
        for (String value : disk.values.values()) check(!value.contains("words"), "no text on disk");

        Phone after = new Phone(disk);
        after.outbox().submit("lost", "7", "42", "words");
        check(after.session.sent.isEmpty() && after.shown.isEmpty(), "the redelivered action is not sent");
        ledger.done("lost");
        check(ledger.unfinished(new HashSet<>()).isEmpty(), "reported once");

        Phone signedOut = new Phone(new Disk());
        ReplyOutbox outbox = signedOut.outbox();
        outbox.submit("t", "7", "42", "words");
        outbox.forget();
        signedOut.session.answer(1, "confirmed");
        outbox.tick();
        check(signedOut.shown.size() == 1 && !outbox.busy() && signedOut.running.isEmpty(), "sign-out drops replies");
    }

    private static void ledger() {
        Disk disk = new Disk();
        ReplyLedger ledger = new ReplyLedger(disk);
        for (int i = 0; i < ReplyLedger.LIMIT + 20; i++)
            check(ledger.claim("t" + i, "chat " + i) == ReplyLedger.Claim.NEW, "claim " + i);
        check(disk.values.size() == ReplyLedger.LIMIT, "bounded");
        check(!disk.values.containsKey("t19") && disk.values.containsKey("t20"), "the oldest are forgotten");
        check(ledger.claim("t20", "chat 20") == ReplyLedger.Claim.SEEN, "recent ones are remembered");
        check("chat 20".equals(ledger.unfinished(new HashSet<>()).get("t20")), "the chat ID is kept whole");
    }
}
