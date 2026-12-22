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
        final List<Consumer<Kind>> checks = new ArrayList<>();
        final Map<Long, NativeSendFlow.Outcome> outcomes = new HashMap<>();
        boolean online = true, live = true, accept = true;
        long next = 1;
        public boolean allowed() { return true; }
        public boolean online(Kind kind) { return online; }
        public void checkThread(String thread, Consumer<Kind> done) { checks.add(done); }
        public long send(String thread, Kind kind, String text) {
            if (!accept) return 0;
            sent.add(thread + "|" + kind + "|" + text);
            return next++;
        }
        public long sendFile(String thread, Kind kind, NativeSendFlow.File file) {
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
        closing();
        sounds();
        System.out.println("ForwardFlowTest: " + assertions + " assertions passed");
    }

    private static void oneAtATime() {
        Session session = new Session();
        ForwardFlow flow = new ForwardFlow(session, "hello", null, () -> {});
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
        ForwardFlow flow = new ForwardFlow(session, "hello", null, () -> {});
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
        ForwardFlow flow = new ForwardFlow(session, null, (kind, done) -> { kinds.add(kind); made.add(done); }, () -> {});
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
        try { new ForwardFlow(session, null, null, () -> {}); } catch (IllegalArgumentException expected) { refused = true; }
        check(refused, "something to send is required");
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
        ForwardFlow flow = new ForwardFlow(session, "hello", null, () -> {});
        flow.press("a");
        flow.press("b");
        check(flow.close() == 2 && flow.close() == 0, "both are reported as dropped, once");
        session.answer(Kind.PLAIN);
        check(session.sent.isEmpty() && !flow.press("c"), "nothing leaves after closing");
        ForwardFlow second = new ForwardFlow(session, "hello", null, () -> {});
        second.press("a");
        second.press("b");
        session.answer(Kind.PLAIN);
        check(second.close() == 1, "the one handed over is not dropped");
        session.end(1, "confirmed");
        second.refresh();
        check(session.sent.size() == 1 && session.checks.isEmpty(), "a waiting chat is dropped");
    }
}
