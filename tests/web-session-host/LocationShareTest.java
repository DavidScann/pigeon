package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/** Host test of sharing a current location. Every point here is made up. */
public final class LocationShareTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    /** A phone and a screen that record what they were asked to do. */
    private static final class Phone implements LocationShare.Host {
        boolean chat = true, permitted = true, on = true, providers = true, queues = true;
        boolean listening, waiting;
        int asked, listens, unlistens;
        long now = 1_000;
        Runnable tick;
        LocationShare.Fix question;
        final List<LocationShare.Problem> problems = new ArrayList<>();
        final List<LocationShare.Fix> sent = new ArrayList<>();

        @Override public boolean chatOpen() { return chat; }
        @Override public boolean permitted() { return permitted; }
        @Override public void askPermission() { asked++; }
        @Override public boolean locationOn() { return on; }
        @Override public boolean listen() { listens++; listening = providers; return providers; }
        @Override public void unlisten() { unlistens++; listening = false; }
        @Override public void tickLater(Runnable next) { tick = next; }
        @Override public void noTick() { tick = null; }
        @Override public long nowMs() { return now; }
        @Override public void showWaiting() { waiting = true; }
        @Override public void showQuestion(LocationShare.Fix fix) { question = fix; }
        @Override public void showProblem(LocationShare.Problem problem) { problems.add(problem); }
        @Override public void close() { waiting = false; question = null; }
        @Override public boolean send(LocationShare.Fix fix) {
            if (queues) sent.add(fix);
            return queues;
        }

        /** Lets time pass, running the ticks that fall due. */
        void pass(long ms) {
            long until = now + ms;
            while (tick != null && now + LocationShare.TICK_MS <= until) {
                now += LocationShare.TICK_MS;
                Runnable due = tick;
                tick = null;
                due.run();
            }
            now = until;
        }
    }

    private static LocationShare asking(Phone phone) {
        LocationShare share = new LocationShare(phone);
        share.start();
        share.position(10.5, -106.25, true, 12.2f, 0);
        check(share.asking() && phone.question != null && !phone.listening, "a fix asks and stops reading");
        return share;
    }

    private static void reading() {
        Phone phone = new Phone();
        LocationShare share = new LocationShare(phone);
        check(phone.listens == 0 && phone.asked == 0, "nothing is read or asked before the tap");
        share.position(1, 2, true, 3, 0);
        share.permission(true);
        share.sendPressed();
        check(phone.listens == 0 && phone.question == null && phone.sent.isEmpty(), "nothing without the tap");

        phone.permitted = false;
        share.start();
        check(phone.asked == 1 && phone.listens == 0, "permission is asked on the tap, and nothing read before it");
        share.permission(false);
        check(phone.problems.equals(List.of(LocationShare.Problem.DENIED)) && phone.listens == 0, "denied is said");
        share.permission(true);
        check(phone.listens == 0, "a late answer starts nothing");

        share.start();
        phone.permitted = true;
        share.permission(true);
        check(phone.listens == 1 && phone.listening && phone.waiting, "granted starts one wait");
        share.end();
        check(!phone.listening && !phone.waiting && phone.tick == null, "cancel removes the listener");

        phone.on = false;
        share.start();
        check(phone.listens == 1 && phone.problems.get(1) == LocationShare.Problem.OFF, "location off is said");
        phone.on = true;
        phone.providers = false;
        share.start();
        check(!phone.listening && phone.tick == null && phone.problems.get(2) == LocationShare.Problem.NO_FIX,
                "nothing to listen to is said");
    }

    private static void fixes() {
        Phone phone = new Phone();
        LocationShare share = new LocationShare(phone);
        share.start();
        share.position(0, 0, true, 5, 0);
        share.position(Double.NaN, 1, true, 5, 0);
        share.position(91, 1, true, 5, 0);
        share.position(1, 181, true, 5, 0);
        share.position(1, 2, false, 0, 0);
        share.position(1, 2, true, Float.NaN, 0);
        share.position(1, 2, true, 5, LocationShare.OLDEST_FIX_MS + 1);
        check(phone.question == null && phone.listening, "no place, no accuracy or old: the wait goes on");
        share.position(1, 2, true, 5, LocationShare.OLDEST_FIX_MS);
        LocationShare.Fix taken = phone.question;
        share.position(3, 4, true, 1, 0);
        check(taken != null && phone.question == taken && !phone.listening, "one fix");

        Phone slow = new Phone();
        LocationShare waited = new LocationShare(slow);
        waited.start();
        slow.pass(LocationShare.FIX_LIMIT_MS - 1);
        check(slow.listening && slow.problems.isEmpty(), "waited for up to the limit");
        slow.pass(LocationShare.TICK_MS);
        check(!slow.listening && !slow.waiting && slow.tick == null
                && slow.problems.equals(List.of(LocationShare.Problem.NO_FIX)), "then given up, listener removed");
        waited.position(1, 2, true, 5, 0);
        check(slow.question == null, "a fix after that opens nothing");
    }

    private static void sending() {
        Phone phone = new Phone();
        LocationShare share = asking(phone);
        check(phone.sent.isEmpty(), "only the button sends");
        phone.queues = false;
        share.sendPressed();
        check(share.asking() && phone.sent.isEmpty() && phone.question != null, "a refused send keeps the question");
        phone.queues = true;
        share.sendPressed();
        share.sendPressed();
        check(phone.sent.size() == 1 && phone.sent.get(0).latitude == 10.5 && !share.asking()
                && phone.question == null, "sent once");

        phone = new Phone();
        share = asking(phone);
        share.end();
        share.sendPressed();
        check(phone.sent.isEmpty() && phone.question == null, "cancel, leaving or app lock: nothing goes");

        phone = new Phone();
        share = asking(phone);
        phone.chat = false;
        share.sendPressed();
        check(phone.sent.isEmpty() && phone.question == null, "another chat: nothing goes");

        phone = new Phone();
        share = asking(phone);
        phone.chat = false;
        phone.pass(LocationShare.TICK_MS);
        check(!share.asking() && phone.question == null && phone.tick == null, "leaving the chat ends the question");

        phone = new Phone();
        share = new LocationShare(phone);
        share.start();
        phone.chat = false;
        phone.pass(LocationShare.TICK_MS);
        check(!phone.listening && !phone.waiting, "leaving the chat ends the wait");
        share.start();
        check(phone.listens == 1, "no chat, no reading");

        phone = new Phone();
        share = new LocationShare(phone);
        share.start();
        share.paused();
        check(!phone.listening && !phone.waiting && phone.tick == null, "nothing is read behind another screen");
        phone = new Phone();
        share = asking(phone);
        share.paused();
        check(share.asking(), "the question stays while the map is looked at");
        phone.now += LocationShare.QUESTION_LIMIT_MS;
        share.sendPressed();
        check(phone.sent.isEmpty() && phone.problems.equals(List.of(LocationShare.Problem.OLD)),
                "an old position is not sent as the current one");
        phone = new Phone();
        share = asking(phone);
        phone.pass(LocationShare.QUESTION_LIMIT_MS);
        check(!share.asking() && phone.problems.equals(List.of(LocationShare.Problem.OLD)), "nor left open");
    }

    private static void words() {
        Locale before = Locale.getDefault();
        try {
            Locale.setDefault(Locale.GERMANY);
            LocationShare.Fix fix = new LocationShare.Fix(-0.5, 106.1234567, 12.2f);
            check(fix.coordinates().equals("-0.5, 106.123457"), fix.coordinates());
            check(fix.geoUri().equals("geo:-0.5,106.123457?q=-0.5,106.123457") && ChatLinks.mappable(fix.geoUri()),
                    fix.geoUri());
            check(LocationShare.degrees(12).equals("12") && LocationShare.degrees(0.000001).equals("0.000001")
                    && LocationShare.degrees(-0.0000001).equals("0") && LocationShare.degrees(-180).equals("-180"),
                    "six decimals at most");
            String asked = LocationShare.question("Sample chat", fix);
            check(asked.startsWith("To Sample chat\n\n-0.5, 106.123457\nAccurate to about 13 m")
                    && asked.contains("can\u2019t be taken back"), asked);
            check(LocationShare.question(null, fix).startsWith("To this chat\n"), "a chat without a name");
            check(!fix.toString().contains("106"), "a fix says nothing of itself");
        } finally {
            Locale.setDefault(before);
        }
        check(!LocationShare.valid(0, 0) && !LocationShare.valid(-0.0000001, 0.0000001) && LocationShare.valid(0, 1)
                && !LocationShare.valid(Double.POSITIVE_INFINITY, 1), "what counts as a point");
    }

    public static void main(String[] args) {
        reading();
        fixes();
        sending();
        words();
        System.out.println("LocationShareTest: " + checks + " checks passed");
    }
}
