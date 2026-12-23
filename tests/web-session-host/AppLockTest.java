package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;

/** When app lock asks again, and that nothing short of a passed check brings a chat back. Times are made up. */
public final class AppLockTest {
    private static int checks;
    private static final long MINUTE = 60_000;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    /** A phone with one chat screen, in one process. */
    private static final class Phone implements LockFlow.Screen {
        AppLock lock = new AppLock();
        LockFlow flow = new LockFlow(this, lock);
        boolean on = true, screenLock = true, alive = true, redraw, keyguard;
        boolean content, covered, secured;
        long now = 1_000_000, after = MINUTE;
        int asks;

        @Override public boolean on() { return on; }
        @Override public long after() { return after; }
        @Override public long now() { return now; }
        @Override public boolean redrawing() { return redraw; }
        @Override public boolean screenLock() { return screenLock; }
        @Override public boolean alive() { return alive; }
        @Override public void hide() { content = false; }
        @Override public void show() { content = true; }
        @Override public void cover() { covered = true; }
        @Override public void uncover() { covered = false; }
        @Override public void describe() { }
        @Override public void secure(boolean value) { secured = value; }
        @Override public boolean ask() { asks++; return keyguard; }

        /** As the screens do: content is built only when not locked. */
        void build() { if (!flow.locked()) content = true; }
        void open() { flow.start(); build(); resume(); }
        /** The cover, when there is one, gets the window once the screen is in front. */
        void resume() { flow.resume(); if (covered) flow.focused(); }
        void leave() { flow.stop(); }
        /** A screen made again, in the same process. */
        void remake() {
            flow = new LockFlow(this, lock);
            content = covered = false;
        }
        boolean hidden() { return !content && covered; }
        boolean shown() { return content && !covered; }
    }

    private static void coldStart() {
        Phone phone = new Phone();
        check(phone.flow.locked(), "a new process is locked before any screen starts");
        phone.flow.start();
        phone.flow.resume();
        check(phone.hidden() && phone.asks == 0, "nothing is asked before the cover has the window");
        phone.flow.focused();
        check(phone.hidden() && phone.secured && phone.asks == 1, "a new process: covered, secured, asked once");
        phone.flow.passed();
        check(phone.shown(), "the passed check builds the chats");
        phone.leave();
        Phone again = new Phone();
        again.now = phone.now;
        again.open();
        check(again.hidden(), "a killed or crashed process asks again at once");
    }

    private static void cancelled() {
        Phone phone = new Phone();
        phone.open();
        // The prompt is cancelled: nothing comes back, and the screen resumes, again and again.
        phone.resume();
        phone.resume();
        check(phone.hidden() && phone.asks == 1, "a cancelled prompt leaves it locked and is not asked again by itself");
        phone.flow.ask();
        check(phone.hidden() && phone.asks == 2, "the button asks again");
        phone.leave();
        phone.now += 10;
        phone.open();
        check(phone.hidden() && phone.asks == 3, "a new visit asks once more");
    }

    private static void keyguardScreen() {
        Phone phone = new Phone();
        phone.keyguard = true;
        phone.after = 0;
        phone.open();
        // The keyguard's screen covers this one, and then answers.
        phone.leave();
        phone.now += 5_000;
        phone.flow.start();
        phone.flow.answered(false);
        phone.resume();
        check(phone.hidden() && phone.asks == 1, "cancelled on the keyguard's screen: locked, no second ask");
        phone.flow.ask();
        phone.leave();
        phone.now += 5_000;
        phone.flow.start();
        phone.flow.answered(true);
        phone.resume();
        check(phone.shown() && phone.asks == 2, "passed there: open, even with no delay");
    }

    private static Phone unlocked(long after) {
        Phone phone = new Phone();
        phone.after = after;
        phone.open();
        phone.flow.passed();
        check(phone.shown(), "unlocked");
        return phone;
    }

    private static void delays() {
        Phone phone = unlocked(MINUTE);
        phone.leave();
        phone.now += MINUTE - 1;
        phone.open();
        check(phone.shown(), "back inside the delay");
        phone.leave();
        phone.now += MINUTE;
        check(phone.flow.locked(), "locked before the screen is started again, as for a notification tap");
        phone.open();
        check(phone.hidden(), "back after the delay: taken down and covered");
        phone.now -= 10 * MINUTE;
        phone.leave();
        phone.open();
        check(phone.hidden(), "once expired, no time brings it back");

        Phone at = unlocked(0);
        at.leave();
        at.open();
        check(at.hidden(), "no delay: any return asks");

        Phone earlier = unlocked(30 * MINUTE);
        earlier.leave();
        earlier.now -= 1;
        earlier.open();
        check(earlier.hidden(), "a time that runs backwards locks");

        Phone staying = unlocked(MINUTE);
        staying.now += 100 * MINUTE;
        staying.flow.resume();
        check(staying.shown(), "a screen in use is not locked under the person");
    }

    private static void turned() {
        Phone phone = unlocked(0);
        phone.redraw = true;
        phone.leave();
        phone.redraw = false;
        phone.remake();
        phone.now += 200;
        phone.open();
        check(phone.shown(), "a turned screen is not a new visit");

        phone.redraw = true;
        phone.leave();
        phone.redraw = false;
        phone.remake();
        phone.now += AppLock.REDRAW_MS;
        phone.open();
        check(phone.hidden(), "a redraw that never came back counts as leaving");

        phone.redraw = true;
        phone.leave();
        phone.redraw = false;
        phone.remake();
        phone.open();
        check(phone.hidden(), "a locked screen stays locked through a turn");
    }

    private static void errands() {
        Phone phone = unlocked(0);
        phone.lock.errand();
        phone.leave();
        phone.now += AppLock.ERRAND_MS - 1;
        phone.open();
        check(phone.shown(), "back from a picker this app opened");
        phone.leave();
        phone.open();
        check(phone.hidden(), "the next leaving has no such grace");
        phone.flow.passed();

        phone.lock.errand();
        phone.leave();
        phone.now += AppLock.ERRAND_MS;
        phone.open();
        check(phone.hidden(), "a picker left open too long");
        phone.flow.passed();

        // A system screen that only paused this one: back in use, then left.
        phone.lock.errand();
        phone.flow.resume();
        phone.leave();
        phone.open();
        check(phone.hidden(), "a trip that is over gives no grace");
    }

    private static void twoScreens() {
        AppLock lock = new AppLock();
        long now = 0;
        lock.started(true, now, 0);
        lock.unlocked();
        lock.started(true, now, 0);
        lock.stopped(now, false);
        now += 10 * MINUTE;
        check(!lock.locked(true, now, 0), "open while the other chat screen is still up");
        lock.stopped(now, false);
        check(lock.locked(true, now, 0), "locked once the last one has stopped");
        lock.stopped(now, false);
        lock.stopped(now, false);
        lock.started(true, now, 0);
        check(lock.locked(true, now, 0), "stray stops change nothing");
    }

    private static void switchedOff() {
        Phone phone = new Phone();
        phone.on = false;
        phone.open();
        check(phone.shown() && !phone.secured && phone.asks == 0, "off: nothing is covered, asked or secured");
        phone.leave();
        phone.on = true;
        phone.now += 10 * MINUTE;
        phone.open();
        check(phone.hidden(), "switched on elsewhere: asked");

        Phone bare = new Phone();
        bare.screenLock = false;
        bare.open();
        check(bare.hidden() && bare.asks == 0, "without a screen lock it stays shut and nothing is asked");

        Phone leaving = new Phone();
        leaving.alive = false;
        leaving.flow.start();
        check(!leaving.covered && leaving.flow.locked(), "a screen being taken away gets no window");
    }

    private static void saved() {
        List<Long> offered = new ArrayList<>();
        for (long delay : AppLock.DELAYS) offered.add(AppLock.delay(delay));
        check(offered.size() == AppLock.LABELS.length && offered.contains(0L)
                && offered.contains(AppLock.DEFAULT_DELAY), "each delay has its words");
        for (long wrong : new long[] {-1, 1, MINUTE + 1, Long.MAX_VALUE})
            check(AppLock.delay(wrong) == 0, "an unknown saved delay is the strictest: " + wrong);
        check("After 5 minutes".equals(AppLock.label(5 * MINUTE)) && "Immediately".equals(AppLock.label(7)), "words");
    }

    public static void main(String[] args) {
        coldStart();
        cancelled();
        keyguardScreen();
        delays();
        turned();
        errands();
        twoScreens();
        switchedOff();
        saved();
        System.out.println("PASS " + checks + " app lock assertions.");
    }
}
