package org.messengpui.nativeapp;

/**
 * What the screen "Restore chat history" says and offers at each stage. No Android types. The stages and
 * steps are numbered as in {@code restore.rs}. Titles and the first explanation are Messenger's.
 */
final class RestoreHistory {
    static final int UNKNOWN = 0, WORKING = 1, READY = 2, JOINED = 3, NO_BACKUP = 4, NO_PIN = 5, FEW_TRIES = 6,
            WRONG_PIN = 7, UNSETTLED = 8, FAILED = 9;
    /** Steps: look the storage up, enter the PIN, and send a kept request again. */
    static final int LOOK = 0, PIN = 1, SETTLE = 2, NONE = -1;
    static final int DIGITS = 6;

    static final String TITLE = "Restore chat history";
    static final String ROW_NOTE = "See older messages of end-to-end encrypted chats on this device";
    static final String EXPLAIN = "Personal chats are secured with end-to-end encryption, so you need to restore "
            + "chat history when you switch devices.";
    static final String PIN_HINT = "Enter your PIN";
    static final String OFFLINE = "Connect to Messenger, with encrypted chats turned on, to restore.";
    static final String NOT_STARTED = "That could not be started. Check the connection. A PIN that was just "
            + "refused is not tried again.";
    static final String PROMPT = "Enter your PIN to restore your chat history";
    static final String LATER = "Not now", DONE = "Done";
    /** In an encrypted chat, over its first saved message. */
    static final String MISSING = "To see missing messages, restore chat history on this device.";
    static final String RESTORE = "Restore now";
    /** Stands by the button, as a right PIN cannot be taken back here. */
    static final String COST = "Restoring adds this phone to the devices of your secure storage. "
            + "Pigeon can\u2019t remove it again.";

    final int stage;
    /** The PIN tries left, or -1 when not known. */
    final int tries;
    final String why;

    RestoreHistory(int stage, int tries, String why) {
        this.stage = stage;
        this.tries = tries;
        this.why = why;
    }

    /** Null when there is no session to ask. */
    static RestoreHistory read(String[] said) {
        if (said == null || said.length != 3 || said[0] == null) return null;
        try {
            int stage = Integer.parseInt(said[0]);
            int tries = said[1] == null || said[1].isEmpty() ? -1 : Integer.parseInt(said[1]);
            return stage < UNKNOWN || stage > FAILED ? null
                    : new RestoreHistory(stage, tries, said[2] == null ? "" : said[2]);
        } catch (NumberFormatException unreadable) {
            return null;
        }
    }

    boolean asksPin() { return stage == READY || stage == WRONG_PIN; }

    /** {@code doing} is the step last started here. */
    String line(int doing) {
        switch (stage) {
            case WORKING: return doing == LOOK ? "Checking your secure storage\u2026" : "Restoring\u2026 Keep the app open.";
            case READY: return left();
            case JOINED: return "Chat history can be restored on this device. Older messages load when you scroll up "
                    + "in an end-to-end encrypted chat.";
            case NO_BACKUP: return "This account has no secure storage, so there is nothing to restore.";
            case NO_PIN: return "Your secure storage has no PIN. This app can only restore with a PIN.";
            case FEW_TRIES: return (tries < 0 ? "Messenger does not say how many PIN tries are left."
                    : left()) + " This app stops here so that you are not locked out. Restore in Messenger instead.";
            case WRONG_PIN: return "Incorrect PIN. " + left();
            case UNSETTLED: return "Messenger did not confirm adding this phone. Trying again sends the same request, "
                    + "so the phone is not added twice.";
            case FAILED: return "Couldn\u2019t restore your chats" + (why.isEmpty() ? "." : " (" + why + ").");
            default: return "";
        }
    }

    private String left() {
        return tries < 0 ? "" : tries == 1 ? "1 PIN try is left." : tries + " PIN tries are left.";
    }

    /** The button's word, or empty for none. */
    String action() {
        switch (stage) {
            case UNKNOWN: return "Continue";
            case READY: case WRONG_PIN: return RESTORE;
            case UNSETTLED: case FAILED: return "Try again";
            default: return "";
        }
    }

    /** What the button starts. */
    int step() {
        return asksPin() ? PIN : stage == UNSETTLED ? SETTLE : stage == UNKNOWN || stage == FAILED ? LOOK : NONE;
    }

    /**
     * Whether to bring this up by itself: the account has a PIN that can be entered here, and this phone does
     * not read the older messages yet. An account without one is never asked.
     */
    static boolean offers(RestoreHistory now) { return now != null && now.asksPin(); }

    /** Where it is kept that the person was asked after logging in, and chose. */
    static String askedKey(String account) { return "restore_asked." + account; }

    static boolean complete(CharSequence pin) {
        if (pin.length() != DIGITS) return false;
        for (int i = 0; i < DIGITS; i++) if (pin.charAt(i) < '0' || pin.charAt(i) > '9') return false;
        return true;
    }

    /** The digits without a String that would stay in memory. The caller clears them. */
    static byte[] bytes(CharSequence pin) {
        byte[] digits = new byte[pin.length()];
        for (int i = 0; i < digits.length; i++) digits[i] = (byte) pin.charAt(i);
        return digits;
    }
}
