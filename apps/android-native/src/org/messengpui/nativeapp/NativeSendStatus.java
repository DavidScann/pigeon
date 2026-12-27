package org.messengpui.nativeapp;

import org.json.JSONArray;
import org.json.JSONObject;

/**
 * Reads one send request's state out of the content-free session status JSON, for both kinds of send.
 *
 * <p>Request numbers come from one counter, so a number appears in at most one list: {@code e2ee.sends}
 * for encrypted chats, top-level {@code sends} for plain ones. Plain states are mapped onto the words
 * {@link NativeE2eeText} already knows: {@code queued}; {@code sent} (on the wire, waiting for Messenger's
 * answer) is shown as {@code sending}; {@code confirmed}; {@code failed/rejected} is {@code rejected}
 * (Messenger refused it). {@code never_left} was still waiting when the session ended.
 * {@code failed/not_sent} means the write to the socket failed, which cannot prove
 * that nothing left the phone, so it is {@code unconfirmed} and the text is never offered back.
 */
final class NativeSendStatus {
    private NativeSendStatus() { }

    /** The request's state, or null when the status does not list it (yet) or cannot be read. */
    static NativeSendFlow.Outcome find(String statusJson, long request) {
        try {
            JSONObject status = new JSONObject(statusJson);
            JSONObject e2ee = status.optJSONObject("e2ee");
            NativeSendFlow.Outcome found = e2ee == null ? null : encrypted(e2ee.optJSONArray("sends"), request);
            return found != null ? found : plain(status.optJSONArray("sends"), request);
        } catch (Exception e) {
            // An unreadable status says nothing about the request.
            return null;
        }
    }

    private static NativeSendFlow.Outcome encrypted(JSONArray sends, long request) {
        JSONObject entry = entry(sends, request);
        if (entry == null) return null;
        String reason = entry.isNull("reason") ? null : entry.optString("reason");
        return new NativeSendFlow.Outcome(entry.optString("state"), reason, entry.isNull("code") ? 0 : entry.optLong("code"));
    }

    private static NativeSendFlow.Outcome plain(JSONArray sends, long request) {
        JSONObject entry = entry(sends, request);
        if (entry == null) return null;
        String reason = entry.isNull("reason") ? null : entry.optString("reason");
        switch (entry.optString("state")) {
            case "held": return new NativeSendFlow.Outcome("held", null, 0);
            case "queued": return new NativeSendFlow.Outcome("queued", null, 0);
            case "sent": return new NativeSendFlow.Outcome("sending", null, 0);
            case "confirmed": return new NativeSendFlow.Outcome("confirmed", null, 0);
            case "failed":
                if ("thread_changed".equals(reason) || "not_your_message".equals(reason) || "unknown_message".equals(reason) || "upload_failed".equals(reason)
                        || "mention_changed".equals(reason) || "never_left".equals(reason)
                        || "cancelled".equals(reason) || "set_incomplete".equals(reason))
                    return new NativeSendFlow.Outcome("not_sent", reason, 0);
                return "rejected".equals(reason) ? new NativeSendFlow.Outcome("rejected", null, 0)
                        : new NativeSendFlow.Outcome("unconfirmed", "transmit_failed", 0);
            default: return new NativeSendFlow.Outcome("unconfirmed", null, 0);
        }
    }

    private static JSONObject entry(JSONArray sends, long request) {
        if (sends == null) return null;
        for (int i = 0; i < sends.length(); i++) {
            JSONObject entry = sends.optJSONObject(i);
            if (entry != null && entry.optLong("request") == request) return entry;
        }
        return null;
    }
}
