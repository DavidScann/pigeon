package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;

/** Asking before joining a group: only the button sends, once, and an unclear end is said so. Synthetic values. */
public final class JoinFlowTest {
    private static int checks;
    private static void check(boolean value) {
        if (!value) throw new AssertionError("join check " + (checks + 1));
        ++checks;
    }

    private static final class Fake implements JoinFlow.Port, JoinFlow.Screen, NewMessageFlow.Timer {
        long handle = 5, answer = 9, now;
        boolean online = true, allowed = true, canJoin, browser;
        String state = "sent", text, opened;
        final List<String> joins = new ArrayList<>();
        Runnable task;

        public long handle() { return handle; }
        public boolean online() { return online; }
        public boolean sendingAllowed() { return allowed; }
        public long join(long session, String hash) {
            joins.add(session + " " + hash);
            return answer;
        }
        public String state(long session, long request) { return state; }
        public void show(String shown, boolean join, boolean inBrowser) {
            text = shown;
            canJoin = join;
            browser = inBrowser;
        }
        public void open(String thread) { opened = thread; }
        public long now() { return now; }
        public void post(Runnable next, long delayMs) { task = next; }
        public void cancel(Runnable next) { if (task == next) task = null; }

        void tick(long ms) {
            now += ms;
            Runnable due = task;
            task = null;
            if (due != null) due.run();
        }
    }

    private static JoinFlow flow(Fake fake) { return new JoinFlow("AbCd1234", fake, fake, fake); }

    public static void main(String[] args) {
        Fake fake = new Fake();
        JoinFlow flow = flow(fake);
        flow.ask();
        check(fake.text.startsWith(JoinFlow.QUESTION) && fake.text.contains("sees that you joined")
                && fake.text.contains("can’t show the group’s name") && fake.canJoin && !fake.browser);
        check(fake.joins.isEmpty() && fake.task == null && !flow.sent());

        // A refusal sends nothing and leaves the button.
        fake.allowed = false;
        flow.tap();
        check(fake.joins.isEmpty() && fake.text.endsWith(ChatManageFlow.SENDING_OFF) && fake.canJoin);
        fake.allowed = true;
        fake.online = false;
        flow.tap();
        check(fake.joins.isEmpty() && fake.text.endsWith(ChatManageFlow.OFFLINE) && fake.canJoin);
        fake.online = true;
        fake.handle = 0;
        flow.tap();
        check(fake.joins.isEmpty() && fake.text.endsWith(ChatManageFlow.OFFLINE));
        fake.handle = 5;
        fake.answer = 0;
        flow.tap();
        check(fake.joins.size() == 1 && fake.text.endsWith(PollFlow.REFUSED) && fake.canJoin && !flow.sent());

        fake.joins.clear();
        fake.answer = 9;
        flow.tap();
        flow.tap();
        check(fake.joins.size() == 1 && "5 AbCd1234".equals(fake.joins.get(0)) && flow.sent());
        check(JoinFlow.JOINING.equals(fake.text) && !fake.canJoin && !fake.browser);
        fake.tick(JoinFlow.POLL_MS);
        check(fake.opened == null && fake.task != null);
        fake.state = "done:42";
        fake.tick(JoinFlow.POLL_MS);
        check("42".equals(fake.opened) && fake.task == null);

        for (String state : new String[] {"failed", "unknown", "absent", "sent", null}) {
            fake = new Fake();
            flow = flow(fake);
            flow.tap();
            fake.state = state;
            fake.tick("sent".equals(state) ? JoinFlow.TIMEOUT_MS : JoinFlow.POLL_MS);
            check(("failed".equals(state) ? JoinFlow.FAILED : JoinFlow.NOT_CONFIRMED).equals(fake.text)
                    && fake.browser && !fake.canJoin && fake.task == null && fake.opened == null);
            flow.tap();
            check(fake.joins.size() == 1);
        }

        // Another session knows nothing of the request, so its number is not read from it.
        fake = new Fake();
        flow = flow(fake);
        flow.tap();
        fake.handle = 6;
        fake.state = "done:42";
        fake.tick(JoinFlow.POLL_MS);
        check(fake.opened == null && JoinFlow.NOT_CONFIRMED.equals(fake.text));

        // A screen made again follows the request and sends nothing.
        fake = new Fake();
        flow = flow(fake);
        flow.restore(5, 9);
        flow.tap();
        fake.state = "done:43";
        fake.tick(JoinFlow.POLL_MS);
        check(fake.joins.isEmpty() && "43".equals(fake.opened) && flow.session() == 5 && flow.request() == 9);

        fake = new Fake();
        flow = flow(fake);
        flow.tap();
        flow.close();
        fake.state = "done:42";
        fake.tick(JoinFlow.POLL_MS);
        check(fake.opened == null);
        fake = new Fake();
        flow = flow(fake);
        flow.close();
        flow.tap();
        check(fake.joins.isEmpty());
        System.out.println("PASS " + checks + " join assertions.");
    }
}
