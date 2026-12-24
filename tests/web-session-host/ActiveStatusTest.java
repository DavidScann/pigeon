package org.messengpui.nativeapp;

import org.messengpui.nativeapp.ActiveStatus.Move;
import org.messengpui.nativeapp.ActiveStatus.Outcome;
import org.messengpui.nativeapp.ActiveStatus.State;

/**
 * What a tap on the account's Active Status switch leads to, how the session's words are read, and what
 * is said and logged of a change.
 */
public final class ActiveStatusTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        checks++;
        if (!condition) throw new AssertionError(label);
    }

    public static void main(String[] args) {
        taps();
        words();
        afterAChange();
        oneSessionAtATime();
        sayings();
        System.out.println("PASS " + checks + " active status checks.");
    }

    private static void taps() {
        for (boolean sending : new boolean[] {false, true})
            for (boolean wanted : new boolean[] {false, true}) {
                check(ActiveStatus.choose(sending, State.UNKNOWN, wanted) == Move.NONE,
                        "a switch that is not known is not pressed");
                check(ActiveStatus.choose(sending, wanted ? State.ON : State.OFF, wanted) == Move.NONE,
                        "nothing to change when it is as asked");
            }
        check(ActiveStatus.choose(false, State.ON, false) == Move.NEEDS_SENDING, "off without sending says so");
        check(ActiveStatus.choose(false, State.OFF, true) == Move.NEEDS_SENDING, "on without sending says so");
        check(ActiveStatus.choose(true, State.ON, false) == Move.ASK_FIRST, "turning off is asked about");
        check(ActiveStatus.choose(true, State.OFF, true) == Move.CHANGE, "turning on is not");
    }

    private static void words() {
        check(ActiveStatus.read(new String[] {"on"}) == State.ON && ActiveStatus.read(new String[] {"off"}) == State.OFF,
                "a read is on or off");
        for (String[] odd : new String[][] {null, {}, {""}, {"ON"}, {"true"}, {"unknown"}})
            check(ActiveStatus.read(odd) == State.UNKNOWN, "anything else is unknown");

        ActiveStatus.Result done = ActiveStatus.result(new String[] {"done", "off"});
        check(done.outcome == Outcome.DONE && done.state == State.OFF, "done, then what was read back");
        check(ActiveStatus.result(new String[] {"failed", "on"}).outcome == Outcome.FAILED, "failed");
        check(ActiveStatus.result(new String[] {"failed", "on"}).state == State.ON, "with what is true");
        check(ActiveStatus.result(new String[] {"refused", ""}).outcome == Outcome.REFUSED, "refused");
        check(ActiveStatus.result(new String[] {"unavailable", ""}).outcome == Outcome.UNAVAILABLE, "unavailable");
        for (String[] odd : new String[][] {null, {}, {"ok"}, {"DONE"}, {""}}) {
            ActiveStatus.Result result = ActiveStatus.result(odd);
            check(result.outcome == Outcome.FAILED && result.state == State.UNKNOWN, "an unreadable word is a failure");
        }
        check(ActiveStatus.result(new String[] {"done"}).state == State.UNKNOWN, "no state read back");
    }

    private static void afterAChange() {
        check(ActiveStatus.after(State.ON, ActiveStatus.result(new String[] {"done", "off"})) == State.OFF,
                "a change shows what was read back");
        check(ActiveStatus.after(State.ON, ActiveStatus.result(new String[] {"failed", "on"})) == State.ON,
                "a failure shows what is true");
        check(ActiveStatus.after(State.ON, ActiveStatus.result(new String[] {"failed", ""})) == State.UNKNOWN,
                "a failure that cannot be read back is not known");
        for (String word : new String[] {"refused", "unavailable"})
            for (State before : State.values())
                check(ActiveStatus.after(before, ActiveStatus.result(new String[] {word, ""})) == before,
                        word + " asked nothing, so nothing changed");
    }

    private static void oneSessionAtATime() {
        ActiveStatus.forget();
        check(ActiveStatus.state(5) == State.UNKNOWN, "nothing known at first");
        ActiveStatus.set(5, State.ON);
        check(ActiveStatus.state(5) == State.ON, "known for the session it was read through");
        check(ActiveStatus.state(6) == State.UNKNOWN && ActiveStatus.state(0) == State.UNKNOWN, "and for no other");
        ActiveStatus.set(6, State.OFF);
        check(ActiveStatus.state(5) == State.UNKNOWN && ActiveStatus.state(6) == State.OFF, "a new session replaces it");
        ActiveStatus.set(0, State.ON);
        check(ActiveStatus.state(0) == State.UNKNOWN && ActiveStatus.state(6) == State.UNKNOWN, "no session, nothing known");
        ActiveStatus.set(7, State.ON);
        ActiveStatus.forget();
        check(ActiveStatus.state(7) == State.UNKNOWN, "forgotten");
    }

    private static void sayings() {
        check(ActiveStatus.TITLE.equals("Active Status"), "the title");
        check(ActiveStatus.NOTE.equals("Show when you're active or recently active. You'll also see when others are."),
                "the subtitle");
        check(ActiveStatus.FALLBACK_NOTE.equals("This app does not show when you are active."), "the fallback");
        check(ActiveStatus.QUESTION_TITLE.equals("Turn off Active Status?"), "the question");
        check(ActiveStatus.QUESTION_MESSAGE.equals("Your friends and contacts won't see when you're active or "
                + "recently active. You'll still appear active in any other apps where Active Status is on."),
                "what it says");
        check(ActiveStatus.message(Outcome.DONE).equals("Successfully updated Active Status"), "success");
        check(ActiveStatus.message(Outcome.FAILED).equals("Error while trying to update Active Status"), "failure");
        check(ActiveStatus.SENDING_OFF.contains("Allow sending"), "a tap without sending says what to turn on");
        for (Outcome outcome : Outcome.values())
            check(!ActiveStatus.message(outcome).isEmpty(), "every outcome is told: " + outcome);

        check("OwnActiveStatus".equals(ActiveStatus.LOG_TAG), "the log tag");
        check(ActiveStatus.readLine(State.ON).equals("read on") && ActiveStatus.readLine(State.OFF).equals("read off")
                && ActiveStatus.readLine(State.UNKNOWN).equals("read unknown"), "a read logs a word");
        check(ActiveStatus.changeLine(false, ActiveStatus.result(new String[] {"done", "off"}))
                .equals("change wanted=off outcome=done state=off"), "a change logs the boolean and the outcome");
        check(ActiveStatus.changeLine(true, ActiveStatus.result(new String[] {"unavailable", ""}))
                .equals("change wanted=on outcome=unavailable state=unknown"), "also when nothing was asked");
    }
}
