package org.messengpui.nativeapp;

/** Plain-language status text. Synthetic values only. */
public final class E2eeStatusTextTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    public static void main(String[] args) {
        // The enable button exists only for not_registered.
        for (String phase : new String[] { "off", "registering", "connecting", "online", "failed", "", null })
            check(!NativeE2eeText.canEnable(phase), "no button in " + phase);
        check(NativeE2eeText.canEnable("not_registered"), "button when not registered");
        check(NativeE2eeText.active("online") && NativeE2eeText.active("not_registered") && !NativeE2eeText.active("failed")
                && !NativeE2eeText.active("off"), "polling phases");

        String idle = NativeE2eeText.summary("not_registered", null, 0, 0, 0, 0);
        check(idle.contains("Nothing is added until you tap"), "consent line");
        check(NativeE2eeText.summary("registering", null, 0, 0, 0, 0).startsWith("Adding this phone"), "registering");
        check(NativeE2eeText.summary("connecting", null, 0, 0, 0, 0).startsWith("Connecting"), "connecting");
        check(NativeE2eeText.summary("off", null, 0, 0, 0, 0).equals("Encrypted chats: not running."), "off");
        check(NativeE2eeText.summary("bogus", null, 5, 5, 5, 5).equals("Encrypted chats: not running."), "unknown phase shows no counts");

        String online = NativeE2eeText.summary("online", null, 1, 2, 3, 4);
        check(online.contains("1 message saved"), "singular");
        check(online.contains("2 encrypted messages could not be decrypted"), "decrypt");
        check(online.contains("3 encrypted messages had no conversation"), "unmapped");
        check(online.contains("4 messages were skipped (unsupported or not accepted)"), "other");
        check(!online.contains("not saved here"), "no missing-target line without the counter");
        String missing = NativeE2eeText.summary("online", null, 0, 0, 0, 1, 2);
        check(missing.contains("2 edits or unsent messages referred to messages that are not saved here"), "missing target");
        check(missing.contains("1 message was skipped"), "singular other");
        check(NativeE2eeText.summary("online", null, 0, 0, 0, 0, 1).contains("1 edit or unsent message referred to a message"), "singular missing");
        check(NativeE2eeText.summary("online", null, 2, 1, 1, 1).contains("2 messages saved"), "plural");
        check(NativeE2eeText.summary("online", null, 0, 1, 1, 1).contains("1 encrypted message could not"), "singular decrypt");

        // A failed registration that created nothing keeps the button and explains why.
        check(NativeE2eeText.summary("not_registered", "registration_rejected", 0, 0, 0, 0).contains("Nothing was changed"), "rejected");

        // The two unresolved outcomes say they are not retried and point at the device list.
        for (String code : new String[] { "previous_attempt_incomplete", "registration_uncertain" }) {
            String text = NativeE2eeText.explain(code);
            check(text.contains("will not be retried automatically") && text.contains("Messenger devices"), code);
            check(!NativeE2eeText.canEnable("failed"), code + " has no retry button");
        }
        check(NativeE2eeText.explain("state_wrong_key").contains("left as it is"), "wrong key");
        check(NativeE2eeText.explain("state_corrupt").contains("left as it is"), "corrupt");
        check(NativeE2eeText.explain("something_new").contains("something_new"), "unknown codes are shown");
        check(NativeE2eeText.explain(null).equals("Unknown reason."), "null");

        // Sign-out removal results are reported plainly, and a local erase failure is its own sentence.
        check(NativeE2eeText.removal(0).isEmpty(), "nothing to remove");
        check(NativeE2eeText.removal(1).equals("This phone was removed from your Messenger devices."), "removed");
        for (int code = 2; code <= 4; code++) check(NativeE2eeText.removal(code).contains("Messenger"), "failure " + code);
        check(NativeE2eeText.removal(2).contains("could not be removed"), "not connected");
        check(NativeE2eeText.removal(3).contains("refused"), "refused");
        check(NativeE2eeText.removal(4).contains("did not answer"), "no answer");
        check(NativeE2eeText.removal(1 | 16).endsWith("could not be fully erased."), "removed, local erase failed");
        check(NativeE2eeText.removal(16).equals("The encrypted-chat data on this phone could not be fully erased."), "only local");
        // The summary says whether sending is on, and counts what was sent from this phone.
        check(NativeE2eeText.summary("online", null, 2, 0, 0, 0, 0, false, 5).contains("(read-only)")
                && !NativeE2eeText.summary("online", null, 2, 0, 0, 0, 0, false, 5).contains("sent from"), "read-only wording when off");
        String sending = NativeE2eeText.summary("online", null, 2, 0, 0, 0, 0, true, 1);
        check(sending.contains("(sending is on)") && sending.contains("1 sent from this phone."), "sending wording");
        check(NativeE2eeText.summary("online", null, 2, 0, 0, 0, 0, true, 0).endsWith("saved on this device."), "no sent count at zero");
        System.out.println("E2eeStatusTextTest ok (" + checks + " checks)");
    }
}
