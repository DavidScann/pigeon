package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;
import org.messengpui.nativeapp.ForwardFlow.State;
import org.messengpui.nativeapp.NativeSendFlow.Kind;

public final class ForwardFlowTest {
    private static int assertions;

    private static void check(boolean value, String what) {
        assertions++;
        if (!value) throw new AssertionError(what);
    }

    private static final class Session implements NativeSendFlow.Sender {
        final List<String> sent = new ArrayList<>();
        final List<String> captions = new ArrayList<>();
        final List<Consumer<Kind>> checks = new ArrayList<>();
        final Map<Long, NativeSendFlow.Outcome> outcomes = new HashMap<>();
        boolean online = true, live = true, accept = true;
        long next = 1;
        long connection = 1, revision;
        public long connection() { return connection; }
        public long routeRevision(String thread) { return revision; }
        public boolean allowed() { return true; }
        public boolean online(Kind kind) { return online; }
        public void checkThread(String thread, Consumer<Kind> done) { checks.add(done); }
        public long send(String thread, Kind kind, String text) {
            if (!accept) return 0;
            sent.add(thread + "|" + kind + "|" + text);
            return next++;
        }
        public long sendFile(String thread, Kind kind, NativeSendFlow.File file) {
            captions.add(file.caption);
            sent.add(thread + "|" + kind + "|file " + file.name);
            return next++;
        }
        public NativeSendFlow.Outcome outcome(long request) { return outcomes.get(request); }
        public boolean live() { return live; }
        void answer(Kind kind) { checks.remove(0).accept(kind); }
        void end(long request, String state) { outcomes.put(request, new NativeSendFlow.Outcome(state, "transmit_failed", 0)); }
    }

    public static void main(String[] args) {
        oneAtATime();
        failuresAndUnknowns();
        files();
        captions();
        several();
        routeChanges();
        closing();
        sounds();
        System.out.println("ForwardFlowTest: " + assertions + " assertions passed");
    }

    private static void oneAtATime() {
        Session session = new Session();
        ForwardFlow flow = new ForwardFlow(session, "hello", null, 1, () -> {});
        check(flow.state("a") == State.READY && flow.line("a").isEmpty() && !flow.busy(), "nothing before a press");
        check(flow.press("a") && flow.press("b") && !flow.press("a") && !flow.press("b"), "a press counts once");
        check(session.checks.size() == 1 && session.sent.isEmpty(), "the route is checked first, one chat at a time");
        Consumer<Kind> route = session.checks.get(0);
        session.answer(Kind.PLAIN);
        route.accept(Kind.PLAIN);
        check(session.sent.equals(java.util.Collections.singletonList("a|PLAIN|hello")), "one request for one press");
        check(!flow.press("a") && flow.state("a") == State.SENDING && flow.state("b") == State.WAITING, "b waits for a");
        flow.refresh();
        check(session.checks.isEmpty(), "no news, nothing next");
        session.end(1, "confirmed");
        flow.refresh();
        check(flow.state("a") == State.SENT && "Sent".equals(flow.line("a")) && !flow.press("a"), "sent once and done");
        session.answer(Kind.ENCRYPTED);
        check(session.sent.size() == 2 && session.sent.get(1).equals("b|ENCRYPTED|hello"), "then b, on its own route");
        flow.refresh();
        check(flow.state("b") == State.SENDING, "the answer for a says nothing about b");
    }

    private static void failuresAndUnknowns() {
        Session session = new Session();
        ForwardFlow flow = new ForwardFlow(session, "hello", null, 1, () -> {});
        flow.press("held");
        session.answer(Kind.REQUEST);
        check(flow.state("held") == State.REFUSED && flow.line("held").equals(Kind.REQUEST.held) && !flow.press("held"), "held");
        flow.press("none");
        session.answer(Kind.READ_ONLY);
        check(flow.state("none") == State.REFUSED && !flow.line("none").isEmpty(), "read-only");
        session.online = false;
        flow.press("a");
        session.answer(Kind.PLAIN);
        check(flow.state("a") == State.FAILED && session.sent.isEmpty(), "offline sends nothing");
        session.online = true;
        session.accept = false;
        check(flow.press("a"), "and can be pressed again");
        session.answer(Kind.PLAIN);
        check(flow.state("a") == State.FAILED && !flow.busy(), "a refused hand-over");
        session.accept = true;
        flow.press("a");
        session.answer(Kind.PLAIN);
        session.end(1, "not_sent");
        flow.refresh();
        check(flow.state("a") == State.FAILED && flow.press("a"), "a proven miss can be tried by hand");
        session.answer(Kind.PLAIN);
        session.end(2, "unconfirmed");
        flow.refresh();
        check(flow.state("a") == State.UNKNOWN && !flow.press("a") && session.sent.size() == 2, "an unknown one never");
        flow.press("b");
        session.answer(Kind.PLAIN);
        session.end(3, "rejected");
        flow.refresh();
        check(flow.state("b") == State.REFUSED && !flow.press("b"), "refused by the server");
        flow.press("c");
        session.answer(Kind.PLAIN);
        session.live = false;
        flow.refresh();
        check(flow.state("c") == State.UNKNOWN && !flow.press("c"), "the session ended first");
    }

    private static void files() {
        Session session = new Session();
        List<Kind> kinds = new ArrayList<>();
        List<Consumer<NativeSendFlow.File>> made = new ArrayList<>();
        ForwardFlow flow = new ForwardFlow(session, null, (index, kind, done) -> { kinds.add(kind); made.add(done); }, 1, () -> {});
        flow.press("a");
        session.answer(Kind.ENCRYPTED);
        check(kinds.size() == 1 && kinds.get(0) == Kind.ENCRYPTED && session.sent.isEmpty(), "made for the route");
        made.get(0).accept(null);
        check(flow.state("a") == State.FAILED, "no file, nothing sent");
        flow.press("a");
        session.answer(Kind.PLAIN);
        NativeSendFlow.File file = new NativeSendFlow.File("Photo.jpg", "image/jpeg", new byte[1], false, 1, 1, new byte[0]);
        made.get(1).accept(file);
        made.get(1).accept(file);
        check(session.sent.equals(java.util.Collections.singletonList("a|PLAIN|file Photo.jpg")), "one file, once");
        boolean refused = false;
        try { new ForwardFlow(session, null, null, 1, () -> {}); } catch (IllegalArgumentException expected) { refused = true; }
        check(refused, "something to send is required");
    }

    private static void captions() {
        Session session = new Session();
        NativeSendFlow.File file = new NativeSendFlow.File("lake.png", "image/png", new byte[1], false, 1, 1, new byte[0]);
        ForwardFlow flow = new ForwardFlow(session, null, (i, k, done) -> done.accept(file), 1, () -> {});
        check(!flow.press("a", null) && flow.press("a", "one") && flow.press("b", "two"), "capture at press time");
        session.answer(Kind.PLAIN);
        session.end(1, "confirmed");
        flow.refresh();
        session.answer(Kind.ENCRYPTED);
        check(session.captions.equals(java.util.Arrays.asList("one", "two")) && file.caption.isEmpty(),
                "a reused file has an independent caption per chat");
        check(session.sent.size()==2 && !flow.press("a","changed"), "captions are never another text message");
        check(new NativeSendFlow.File("a.webp", "image/webp", new byte[1], true, 1, 1, new byte[0])
                .withCaption("words") == null && !NativeSendFlow.File.supportsCaption("application/pdf"), "no silent caption loss");
        check(new ForwardFlow(session, null, (i, k, done) -> {}, 2, () -> {}).press("c","words")==false,
                "no ambiguous album caption");
    }

    private static void several() {
        Session session = new Session();
        List<Integer> asked = new ArrayList<>();
        boolean[] broken = {false};
        ForwardFlow flow = new ForwardFlow(session, null, (index, kind, done) -> {
            asked.add(index);
            done.accept(broken[0] ? null
                    : new NativeSendFlow.File("" + index, "image/jpeg", new byte[1], false, 1, 1, new byte[0]));
        }, 3, () -> {});
        flow.press("a");
        flow.press("b");
        session.answer(Kind.PLAIN);
        check(session.sent.equals(java.util.Collections.singletonList("a|PLAIN|file 0"))
                && flow.line("a").equals("Sending 1 of 3…"), "the first file alone");
        flow.refresh();
        check(session.checks.isEmpty() && session.sent.size() == 1, "the next waits for an answer");
        session.end(1, "confirmed");
        flow.refresh();
        check(flow.state("a") == State.WAITING && flow.busy() && flow.state("b") == State.WAITING, "a is not done");
        broken[0] = true;
        session.answer(Kind.PLAIN);
        check(flow.state("a") == State.FAILED && flow.line("a").equals("1 of 3 sent. Couldn\u2019t open the file."),
                "says how far it came: " + flow.line("a"));
        broken[0] = false;
        check(flow.press("a"), "the rest can be tried");
        session.answer(Kind.READ_ONLY);
        check(flow.state("b") == State.REFUSED && flow.line("b").equals("You can\u2019t send to this chat"), "b had its turn");
        session.answer(Kind.PLAIN);
        check(session.sent.size() == 2 && session.sent.get(1).equals("a|PLAIN|file 1"), "and starts after what arrived");
        session.end(2, "confirmed");
        flow.refresh();
        session.answer(Kind.PLAIN);
        session.end(3, "confirmed");
        flow.refresh();
        check(flow.state("a") == State.SENT && flow.line("a").equals("Sent") && !flow.busy(), "all three");
        check(session.sent.size() == 3 && asked.equals(java.util.Arrays.asList(0, 1, 1, 2)), "each arrived once");

        flow.press("c");
        session.answer(Kind.ENCRYPTED);
        session.end(4, "confirmed");
        flow.refresh();
        session.answer(Kind.ENCRYPTED);
        session.end(5, "unconfirmed");
        flow.refresh();
        check(flow.state("c") == State.UNKNOWN && flow.line("c").startsWith("1 of 3 sent. ") && !flow.press("c")
                && session.sent.size() == 5, "an unknown one stops the rest");
        flow.press("d");
        session.answer(Kind.PLAIN);
        check(flow.close() == 1, "a chat that misses the rest is reported");
        session.end(6, "confirmed");
        flow.refresh();
        check(session.sent.size() == 6 && session.checks.isEmpty(), "nothing more after closing");
        boolean refused = false;
        try { new ForwardFlow(session, "text", null, 2, () -> {}); } catch (IllegalArgumentException expected) { refused = true; }
        check(refused, "text is one message");
    }

    private static void routeChanges() {
        Session session = new Session();
        List<Consumer<NativeSendFlow.File>> made = new ArrayList<>();
        ForwardFlow flow = new ForwardFlow(session, null, (i, k, done) -> made.add(done), 2, () -> {});
        NativeSendFlow.File file = new NativeSendFlow.File("a", "image/png", new byte[1], false, 1, 1, new byte[0]);
        flow.press("a");
        session.answer(Kind.ENCRYPTED);
        session.revision++;
        made.get(0).accept(file);
        check(session.sent.isEmpty() && flow.state("a") == State.REFUSED, "no handoff to a changed chat");
        flow.press("b");
        session.connection++;
        session.answer(Kind.PLAIN);
        check(made.size() == 1 && flow.state("b") == State.FAILED, "route answer from an old session");
        flow.press("b");
        session.answer(Kind.PLAIN);
        made.get(1).accept(file);
        session.end(1, "confirmed");
        session.connection++;
        flow.refresh();
        check(session.sent.size() == 1 && flow.state("b") == State.FAILED && flow.line("b").startsWith("1 of 2 sent.")
                && session.checks.isEmpty(), "reconnect between files needs a fresh press");
        flow.press("c");
        session.answer(Kind.PLAIN);
        flow.close();
        made.get(2).accept(file);
        check(session.sent.size() == 1, "cancel while preparing sends nothing");
    }

    private static void sounds() {
        byte[] opus = new byte[40];
        System.arraycopy("OpusHead".getBytes(java.nio.charset.StandardCharsets.US_ASCII), 0, opus, 28, 8);
        check(ForwardFlow.audioMime("audio/ogg", opus, true).equals("audio/ogg; codecs=opus"), "Opus is named");
        check(ForwardFlow.audioMime("audio/ogg", new byte[40], true).equals("application/octet-stream")
                && ForwardFlow.audioMime("audio/ogg", new byte[4], false).equals("audio/ogg"), "other Ogg");
        check(ForwardFlow.audioMime("audio/mp4", opus, true).equals("audio/mp4"), "MP4 stays");
        check(ForwardFlow.audioMime("audio/mpeg", opus, true).equals("application/octet-stream")
                && ForwardFlow.audioMime("audio/mpeg", opus, false).equals("audio/mpeg"), "MP3 is a file when encrypted");
    }

    private static void closing() {
        Session session = new Session();
        ForwardFlow flow = new ForwardFlow(session, "hello", null, 1, () -> {});
        flow.press("a");
        flow.press("b");
        check(flow.close() == 2 && flow.close() == 0, "both are reported as dropped, once");
        session.answer(Kind.PLAIN);
        check(session.sent.isEmpty() && !flow.press("c"), "nothing leaves after closing");
        ForwardFlow second = new ForwardFlow(session, "hello", null, 1, () -> {});
        second.press("a");
        second.press("b");
        session.answer(Kind.PLAIN);
        check(second.close() == 1, "the one handed over is not dropped");
        session.end(1, "confirmed");
        second.refresh();
        check(session.sent.size() == 1 && session.checks.isEmpty(), "a waiting chat is dropped");
    }
}
