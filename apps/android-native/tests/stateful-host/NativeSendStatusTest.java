package org.messengpui.nativeapp;

/** Reads plain and encrypted send states out of synthetic status JSON. */
public final class NativeSendStatusTest {
    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }

    private static String plain(String state, String reason) {
        return "{\"phase\":\"live\",\"sends\":[{\"request\":7,\"state\":\"" + state + "\",\"reason\":"
                + (reason == null ? "null" : "\"" + reason + "\"") + "}],\"e2ee\":{\"sends\":[]}}";
    }

    private static void expect(String json, long request, String state) {
        NativeSendFlow.Outcome outcome = NativeSendStatus.find(json, request);
        check(outcome != null && outcome.state.equals(state), "request " + request + " should read " + state
                + " but read " + (outcome == null ? "nothing" : outcome.state));
    }

    private static void savedInboxAvailability() {
        for (String status : new String[] {null, "{\"phase\":\"starting\"}", "{\"phase\":\"bootstrapping\"}",
                "{\"phase\":\"syncing\"}", "{\"phase\":\"failed\",\"error\":\"http\"}",
                "{\"phase\":\"disconnected\",\"permanent\":false}"}) {
            MessengerSyncState.Snapshot cached = new MessengerSyncState.Snapshot(
                    MessengerSyncState.Phase.RUNNING, 11, "7", status, false);
            check(cached.canOpenInbox("7") && !cached.canOpenInbox("8") && !cached.canOpenInbox(null),
                    "offline reads are bound to the session owner");
            check(!cached.canSend(NativeSendFlow.Kind.PLAIN) && !cached.canSend(NativeSendFlow.Kind.ENCRYPTED),
                    "saved rows grant no network access");
            boolean failed = status != null && (status.contains("failed") || status.contains("disconnected"));
            check((failed ? "Offline" : "Connecting…").equals(cached.connectionLine()), "temporary state");
        }
        for (MessengerSyncState.Phase phase : MessengerSyncState.Phase.values()) {
            check(!new MessengerSyncState.Snapshot(phase, 0, "7", null, false).canOpenInbox("7"),
                    "a file alone never opens Chats");
        }
        MessengerSyncState.Snapshot ended = new MessengerSyncState.Snapshot(MessengerSyncState.Phase.RUNNING,
                11, "7", "{\"phase\":\"failed\",\"error\":\"account_mismatch\",\"permanent\":true}", false);
        check(ended.rejected() && !ended.canOpenInbox("7"), "a rejected session no longer has offline access");
    }

    public static void main(String[] args) {
        savedInboxAvailability();
        // The native route codes, and which of them leave the composer closed with a reason.
        NativeSendFlow.Kind[] routes = {NativeSendFlow.Kind.READ_ONLY, NativeSendFlow.Kind.PLAIN,
                NativeSendFlow.Kind.ENCRYPTED, NativeSendFlow.Kind.REQUEST, NativeSendFlow.Kind.SPAM,
                NativeSendFlow.Kind.HIDDEN, NativeSendFlow.Kind.BLOCKED};
        for (int code = 0; code < routes.length; code++) {
            check(NativeSessionSender.kind(code) == routes[code], "route " + code);
            check(routes[code].sends() == (code == 1 || code == 2), "sendable " + code);
            check((routes[code].held != null) == (code >= 3), "reason " + code);
        }
        check(NativeSessionSender.kind(routes.length) == NativeSendFlow.Kind.READ_ONLY, "an unknown route is read-only");
        check("Accept this request to reply".equals(NativeSendFlow.Kind.REQUEST.held), "request wording");
        check("You blocked this person. Unblock to reply.".equals(NativeSendFlow.Kind.BLOCKED.held), "blocked wording");

        expect(plain("queued", null), 7, "queued");
        expect(plain("sent", null), 7, "sending");
        check(!NativeE2eeText.sendIsFinal("sending"), "on the wire is not final");
        expect(plain("confirmed", null), 7, "confirmed");
        expect(plain("failed", "rejected"), 7, "rejected");
        expect(plain("failed", "not_sent"), 7, "unconfirmed");
        expect(plain("failed", "upload_failed"), 7, "not_sent");
        expect(plain("failed", "thread_changed"), 7, "not_sent");
        expect(plain("failed", "unconfirmed"), 7, "unconfirmed");
        expect(plain("failed", "mention_changed"), 7, "not_sent");
        expect(plain("failed", "never_left"), 7, "not_sent");
        expect(plain("failed", "session_ended"), 7, "unconfirmed");
        check(!NativeE2eeText.sendNotSent("unconfirmed"), "a failed write never returns the text");
        check(NativeSendStatus.find(plain("queued", null), 8) == null, "another request is not listed");
        check(NativeSendStatus.find(plain("queued", null).replace("\"sends\":[{", "\"sends\":[{\"x\":1},{"), 7) != null, "odd entries are skipped");

        String both = "{\"sends\":[{\"request\":3,\"state\":\"confirmed\",\"reason\":null}],"
                + "\"e2ee\":{\"sends\":[{\"request\":4,\"state\":\"rejected\",\"reason\":null,\"code\":1357001}]}}";
        expect(both, 3, "confirmed");
        expect(both, 4, "rejected");
        check(NativeSendStatus.find(both, 4).code == 1357001, "the e2ee code is kept");
        expect("{\"e2ee\":{\"sends\":[{\"request\":4,\"state\":\"not_sent\",\"reason\":\"no_devices\"}]}}", 4, "not_sent");

        check(NativeSendStatus.find("{}", 1) == null, "no lists");
        check(NativeSendStatus.find("not json", 1) == null, "unreadable status");
        check(NativeSendStatus.find(null, 1) == null, "no status");
        String base = MessengerSyncState.signature("{\"e2ee\":{}}");
        MessengerSyncState.Snapshot appearance = new MessengerSyncState.Snapshot(MessengerSyncState.Phase.RUNNING,
                11, "7", "{\"appearance\":17,\"e2ee\":{}}", false);
        check(appearance.appearance == 17 && base.equals(appearance.inboxSignature),
                "a picture or color update requires no message or notification read");
        MessengerSyncState.Snapshot plainOnly = new MessengerSyncState.Snapshot(MessengerSyncState.Phase.RUNNING,
                11, "7", "{\"phase\":\"live\",\"e2ee\":{\"phase\":\"connecting\"}}", false);
        check(plainOnly.canSend(NativeSendFlow.Kind.PLAIN) && !plainOnly.canSend(NativeSendFlow.Kind.ENCRYPTED),
                "plain readiness");
        check(plainOnly.canOpenInbox("7") && plainOnly.connectionLine().isEmpty(), "first successful sync");
        MessengerSyncState.Snapshot sealedOnly = new MessengerSyncState.Snapshot(MessengerSyncState.Phase.RUNNING,
                11, "7", "{\"phase\":\"connecting\",\"e2ee\":{\"phase\":\"online\"}}", false);
        check(!sealedOnly.canSend(NativeSendFlow.Kind.PLAIN) && sealedOnly.canSend(NativeSendFlow.Kind.ENCRYPTED),
                "separate encrypted readiness");
        check(!MessengerSyncState.IDLE.canSend(NativeSendFlow.Kind.PLAIN)
                && !sealedOnly.canSend(NativeSendFlow.Kind.READ_ONLY), "no sender for idle or read-only");
        int[] told = {0};
        Runnable listener = () -> told[0]++;
        MessengerSyncState.listen(listener);
        MessengerSyncState.set(plainOnly);
        MessengerSyncState.set(plainOnly);
        MessengerSyncState.unlisten(listener);
        MessengerSyncState.set(sealedOnly);
        check(told[0] == 1, "a screen is told once of what is new, and not after it left");
        for (String state : new String[] {"queued", "sent", "confirmed", "failed"})
            check(new MessengerSyncState.Snapshot(MessengerSyncState.Phase.RUNNING, 11, "7", plain(state, null), false)
                    .sending == (state.equals("queued") || state.equals("sent")), "on its way: " + state);
        check(NativeE2eeText.registers("not_registered", 0) && !NativeE2eeText.registers("not_registered", NativeE2eeText.MAX_TRIES)
                && !NativeE2eeText.registers("online", 0) && !NativeE2eeText.registers("off", 0),
                "a new login registers this phone by itself, a few times at most");
        NativeSendFlow.Tracking tracking = new NativeSendFlow.Tracking();
        tracking.sentOn = 11;
        NativeSessionSender resumed = new NativeSessionSender(null, "7", new java.io.File("fixture"),
                Runnable::run, Runnable::run, tracking);
        MessengerSyncState.set(new MessengerSyncState.Snapshot(MessengerSyncState.Phase.RUNNING,
                11, "7", plain("confirmed", null), false));
        check(resumed.live() && "confirmed".equals(resumed.outcome(7).state), "read outcome on original handle");
        MessengerSyncState.set(new MessengerSyncState.Snapshot(MessengerSyncState.Phase.RUNNING,
                12, "7", plain("confirmed", null), false));
        check(!resumed.live() && resumed.outcome(7)==null, "ignore reused request number on new handle");
        MessengerSyncState.set(new MessengerSyncState.Snapshot(MessengerSyncState.Phase.RUNNING,
                11, "17", plain("confirmed", null), false));
        check(!resumed.live() && resumed.outcome(7)==null, "no cross-account outcome");
        MessengerSyncState.set(MessengerSyncState.IDLE);
        check(!base.equals(MessengerSyncState.signature("{\"changes\":1}")), "refresh plain reactions and read state");
        for (String field : new String[]{"edited", "unsent", "reacted"}) {
            String changed = MessengerSyncState.signature("{\"e2ee\":{\"" + field + "\":1}}");
            check(!changed.equals(base), "refresh for " + field + " without an insert");
        }
        System.out.println("NativeSendStatusTest ok");
    }
}
