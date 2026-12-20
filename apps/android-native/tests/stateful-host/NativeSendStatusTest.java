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

    public static void main(String[] args) {
        expect(plain("queued", null), 7, "queued");
        expect(plain("sent", null), 7, "sending");
        check(!NativeE2eeText.sendIsFinal("sending"), "on the wire is not final");
        expect(plain("confirmed", null), 7, "confirmed");
        expect(plain("failed", "rejected"), 7, "rejected");
        expect(plain("failed", "not_sent"), 7, "unconfirmed");
        expect(plain("failed", "upload_failed"), 7, "not_sent");
        expect(plain("failed", "thread_changed"), 7, "not_sent");
        expect(plain("failed", "unconfirmed"), 7, "unconfirmed");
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
        check(!base.equals(MessengerSyncState.signature("{\"changes\":1}")), "refresh plain reactions and read state");
        for (String field : new String[]{"edited", "unsent", "reacted"}) {
            String changed = MessengerSyncState.signature("{\"e2ee\":{\"" + field + "\":1}}");
            check(!changed.equals(base), "refresh for " + field + " without an insert");
        }
        System.out.println("NativeSendStatusTest ok");
    }
}
