package org.messengpui.nativeapp;

/**
 * The account's own Active Status on Messenger, as Settings shows and changes it. No Android types,
 * so a host test can drive it. {@link WebSessionStatusActivity} reads it when Settings opens and
 * changes it only after a person chose to; the session does the asking, and refuses a change while
 * "Allow sending (beta)" is off.
 *
 * <p>Only the state is kept, in memory, for the session it was read through. Nothing here is logged but
 * a yes or a no and how the change went.
 */
final class ActiveStatus {
    /** What the account says. Unknown covers a read that is still on its way and one that failed. */
    enum State { UNKNOWN, ON, OFF }

    /** What a tap on the switch leads to. */
    enum Move { NONE, NEEDS_SENDING, ASK_FIRST, CHANGE }

    /** How a change ended, as the session reports it. */
    enum Outcome { DONE, FAILED, REFUSED, UNAVAILABLE }

    /** The session's answer to a change: its outcome and the state it read back, or unknown. */
    static final class Result {
        final Outcome outcome;
        final State state;

        Result(Outcome outcome, State state) {
            this.outcome = outcome;
            this.state = state;
        }
    }

    static final String LOG_TAG = "OwnActiveStatus";
    static final String TITLE = "Active Status";
    static final String NOTE = "Show when you're active or recently active. You'll also see when others are.";
    /** While the state is loading or could not be read: what this app has always said. */
    static final String FALLBACK_NOTE = "This app does not show when you are active.";
    static final String QUESTION_TITLE = "Turn off Active Status?";
    static final String QUESTION_MESSAGE = "Your friends and contacts won't see when you're active or "
            + "recently active. You'll still appear active in any other apps where Active Status is on.";
    static final String CHANGED = "Successfully updated Active Status";
    static final String FAILED = "Error while trying to update Active Status";
    static final String SENDING_OFF = "Nothing was changed. Turn on Allow sending in Settings first.";
    static final String REFUSED = "Nothing was changed. Turn on Allow sending and wait until you are connected.";
    static final String UNAVAILABLE = "Nothing was changed. Your Active Status settings could not be read yet.";

    private static volatile long session;
    private static volatile State known = State.UNKNOWN;

    private ActiveStatus() {}

    /** What the session said was read: one line, "on" or "off"; anything else, or none, is unknown. */
    static State read(String[] lines) {
        return state(lines != null && lines.length > 0 ? lines[0] : null);
    }

    private static State state(String word) {
        if ("on".equals(word)) return State.ON;
        if ("off".equals(word)) return State.OFF;
        return State.UNKNOWN;
    }

    /** What the session said of a change: its outcome, then the state read back. */
    static Result result(String[] lines) {
        Outcome outcome = Outcome.FAILED;
        if (lines != null && lines.length > 0) {
            if ("done".equals(lines[0])) outcome = Outcome.DONE;
            else if ("refused".equals(lines[0])) outcome = Outcome.REFUSED;
            else if ("unavailable".equals(lines[0])) outcome = Outcome.UNAVAILABLE;
        }
        return new Result(outcome, lines != null && lines.length > 1 ? state(lines[1]) : State.UNKNOWN);
    }

    /**
     * What a tap leads to. A row that is not known is not pressed; one that already is as asked does
     * nothing. Without Allow sending nothing is asked of the server, and the person is told why. Turning
     * off is asked about first.
     */
    static Move choose(boolean sending, State now, boolean wanted) {
        if (now == State.UNKNOWN || (now == State.ON) == wanted) return Move.NONE;
        if (!sending) return Move.NEEDS_SENDING;
        return wanted ? Move.CHANGE : Move.ASK_FIRST;
    }

    /** The state to show once a change ended. A change that asked nothing leaves it as it was. */
    static State after(State before, Result result) {
        return result.outcome == Outcome.REFUSED || result.outcome == Outcome.UNAVAILABLE ? before : result.state;
    }

    /** What to tell the person of how a change ended. */
    static String message(Outcome outcome) {
        switch (outcome) {
            case DONE: return CHANGED;
            case REFUSED: return REFUSED;
            case UNAVAILABLE: return UNAVAILABLE;
            case FAILED: default: return FAILED;
        }
    }

    /** The state of this session, or unknown for another one. */
    static State state(long handle) { return handle != 0 && handle == session ? known : State.UNKNOWN; }

    static void set(long handle, State state) {
        session = handle;
        known = handle == 0 ? State.UNKNOWN : state;
    }

    /** Nothing is known any more: the session or the account is gone. */
    static void forget() { set(0, State.UNKNOWN); }

    /** The log line of a read: the answer, as a word. */
    static String readLine(State state) { return "read " + word(state); }

    /** The log line of a change: what was asked, how it ended and what the account says. */
    static String changeLine(boolean wanted, Result result) {
        return "change wanted=" + (wanted ? "on" : "off") + " outcome=" + result.outcome.name().toLowerCase(java.util.Locale.ROOT)
                + " state=" + word(result.state);
    }

    private static String word(State state) {
        return state == State.ON ? "on" : state == State.OFF ? "off" : "unknown";
    }
}
