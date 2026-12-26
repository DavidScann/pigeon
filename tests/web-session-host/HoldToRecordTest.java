package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;

/** The microphone's press and hold: what a tap, a hold, a slide and a lost touch each leave behind. */
public final class HoldToRecordTest {
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    private static final class Fake implements HoldToRecord.Recorder {
        boolean starts = true;
        final List<String> calls = new ArrayList<>();
        final HoldToRecord press = new HoldToRecord(this, 100, 60);
        @Override public boolean start() { calls.add("start"); return starts; }
        @Override public void lock() { calls.add("lock"); }
        @Override public void finish() { calls.add("finish"); press.ended(); }
        @Override public void discard(boolean tooShort) { calls.add(tooShort ? "short" : "discard"); press.ended(); }
        String told() { return String.join(" ", calls); }
    }

    public static void main(String[] args) {
        Fake tap = new Fake();
        tap.press.down(0, 0);
        check(tap.press.up(100) && tap.calls.isEmpty(), "a tap is the button's own, and records nothing here");
        tap.press.held(500);
        check(tap.calls.isEmpty() && !tap.press.holding(), "a late timer after the finger left starts nothing");

        Fake held = new Fake();
        held.press.down(10, 10);
        held.press.held(400);
        held.press.held(400);
        check(held.told().equals("start") && held.press.holding() && !held.press.leaving(), "starts once");
        held.press.move(40, 40);
        check(!held.press.leaving(), "a small movement is nothing");
        check(!held.press.up(400 + HoldToRecord.MIN_MILLIS), "letting go of a hold is no tap");
        check(held.told().equals("start finish"), "and sends it");
        held.press.up(9000);
        held.press.cancel();
        check(held.told().equals("start finish"), "once");

        Fake brief = new Fake();
        brief.press.down(0, 0);
        brief.press.held(400);
        brief.press.up(400 + HoldToRecord.MIN_MILLIS - 1);
        check(brief.told().equals("start short"), "a very short hold keeps nothing");

        for (float[] to : new float[][] {{-101, 0}, {-101, 50}, {-120, -90}}) {
            Fake slid = new Fake();
            slid.press.down(0, 0);
            slid.press.held(400);
            slid.press.move(to[0], to[1]);
            check(slid.press.leaving(), "far enough to the start side, also a little up");
            slid.press.up(5000);
            check(slid.told().equals("start discard"), "sliding away keeps nothing");
        }
        Fake other = new Fake();
        other.press.down(0, 0);
        other.press.held(400);
        other.press.move(150, 150);
        check(!other.press.leaving() && other.press.holding() && other.press.sideways() == 0 && other.press.upwards() == 0, "to the end or down is nothing");
        other.press.move(-50, -30);
        check(other.press.sideways() == .5f && other.press.upwards() == .5f, "halfway to both");

        Fake locked = new Fake();
        locked.press.down(0, 0);
        locked.press.held(400);
        locked.press.move(-20, -61);
        check(locked.told().equals("start lock") && !locked.press.holding(), "slid up: it goes on by itself");
        locked.press.move(-300, 0);
        check(!locked.press.up(5000) && !locked.press.leaving() && locked.told().equals("start lock"), "whatever the finger does then");
        locked.press.cancel();
        check(locked.told().equals("start lock"), "a touch lost after it too");

        Fake back = new Fake();
        back.press.down(0, 0);
        back.press.held(400);
        back.press.move(-200, 0);
        back.press.move(0, 0);
        check(!back.press.leaving(), "sliding back takes it back");
        back.press.up(5000);
        check(back.told().equals("start finish"), "and it is kept");

        Fake lost = new Fake();
        lost.press.down(0, 0);
        lost.press.held(400);
        lost.press.cancel();
        lost.press.up(5000);
        check(lost.told().equals("start discard") && !lost.press.holding(), "a lost touch keeps nothing");

        Fake early = new Fake();
        early.press.down(0, 0);
        early.press.cancel();
        early.press.held(400);
        check(early.calls.isEmpty(), "a touch lost before the delay starts nothing");

        Fake wandered = new Fake();
        wandered.press.down(0, 0);
        wandered.press.move(0, -300);
        wandered.press.held(400);
        check(wandered.calls.isEmpty() && !wandered.press.up(500), "moved away before the delay: nothing at all");

        Fake refused = new Fake();
        refused.starts = false;
        refused.press.down(0, 0);
        refused.press.held(400);
        check(!refused.press.holding() && !refused.press.up(5000) && refused.told().equals("start"),
                "when nothing started, letting go does nothing and is no tap");

        Fake over = new Fake();
        over.press.down(0, 0);
        over.press.held(400);
        over.press.ended();
        over.press.up(9000);
        over.press.cancel();
        check(over.told().equals("start"), "a recording that ended elsewhere is not ended again");
        System.out.println("HoldToRecordTest: " + assertions + " assertions passed");
    }
}
