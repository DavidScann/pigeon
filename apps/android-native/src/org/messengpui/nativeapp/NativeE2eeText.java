package org.messengpui.nativeapp;

/**
 * Plain-language text for the encrypted-chat part of the status screen. Pure functions over the
 * content-free status fields: a phase, a registered flag, an error code and counts. Nothing here
 * can carry a name, a key or message text.
 */
final class NativeE2eeText {
    private NativeE2eeText() {}

    /** How often one login registers this phone by itself. */
    static final int MAX_TRIES = 3;

    static String triesKey(String account) { return "e2ee_tries." + account; }

    /** Whether to register this phone now, without being asked. */
    static boolean registers(String phase, int tries) { return canEnable(phase) && tries < MAX_TRIES; }

    /** The "Enable encrypted chats" button exists only while the device is not registered. */
    static boolean canEnable(String phase) { return "not_registered".equals(phase); }

    /** Whether the screen should keep polling for this phase even when the web session has ended. */
    static boolean active(String phase) {
        return "not_registered".equals(phase) || "registering".equals(phase)
                || "connecting".equals(phase) || "online".equals(phase);
    }

    static String summary(String phase, String error, long saved, long decryptFailures, long unmapped, long other) {
        return summary(phase, error, saved, decryptFailures, unmapped, other, 0);
    }

    /**
     * @param other messages that were not saved or applied: an unsupported kind, or an edit or unsend that was not
     *     accepted
     * @param missingTarget edits and unsends dropped because the message they change is not saved on this phone
     */
    static String summary(String phase, String error, long saved, long decryptFailures, long unmapped, long other,
            long missingTarget) {
        return summary(phase, error, saved, decryptFailures, unmapped, other, missingTarget, false, 0);
    }

    /**
     * @param sending whether the person switched "Allow sending" on, so "online" says it is not read-only
     * @param sent texts from this phone that Messenger confirmed
     */
    static String summary(String phase, String error, long saved, long decryptFailures, long unmapped, long other,
            long missingTarget, boolean sending, long sent) {
        StringBuilder text = new StringBuilder();
        switch (phase == null ? "" : phase) {
            case "not_registered":
                text.append("Encrypted chats are off. To read them here, this phone has to be added as a device on your"
                        + " Messenger account. Nothing is added until you tap \"Enable encrypted chats\".");
                if (error != null && !error.isEmpty()) text.append("\n").append(explain(error));
                break;
            case "registering": text.append("Adding this phone to your Messenger account…"); break;
            case "connecting": text.append("Connecting to encrypted chats…"); break;
            case "online": text.append(sending ? "Encrypted chats are connected (sending is on). "
                    : "Encrypted chats are connected (read-only). ").append(saved)
                    .append(saved == 1 ? " message" : " messages").append(" saved on this device.");
                if (sending && sent > 0) text.append(' ').append(sent).append(" sent from this phone.");
                break;
            case "failed": text.append("Encrypted chats stopped. ").append(explain(error)); break;
            default: return "Encrypted chats: not running.";
        }
        if (decryptFailures > 0) text.append("\n").append(decryptFailures).append(decryptFailures == 1
                ? " encrypted message could not be decrypted." : " encrypted messages could not be decrypted.");
        if (unmapped > 0) text.append("\n").append(unmapped).append(unmapped == 1
                ? " encrypted message had no conversation to go in." : " encrypted messages had no conversation to go in.");
        if (missingTarget > 0) text.append("\n").append(missingTarget).append(missingTarget == 1
                ? " edit or unsent message referred to a message that is not saved here."
                : " edits or unsent messages referred to messages that are not saved here.");
        if (other > 0) text.append("\n").append(other).append(other == 1
                ? " message was skipped (unsupported or not accepted)." : " messages were skipped (unsupported or not accepted).");
        return text.toString();
    }

    /** Whether a send state is the end of that request. Queued and sending are not. */
    static boolean sendIsFinal(String state) {
        return "confirmed".equals(state) || "rejected".equals(state) || "unconfirmed".equals(state) || "not_sent".equals(state);
    }

    /** Whether the state proves that nothing was transmitted, which is the only case where the text may come back. */
    static boolean sendNotSent(String state) { return "not_sent".equals(state); }

    /**
     * What to tell the person about one send. Never contains message text.
     *
     * @param code Messenger's error number for a refusal, or this app's reason number
     */
    static String sendState(String state, String reason, long code) {
        switch (state == null ? "" : state) {
            case "queued": case "sending": case "held": return "Sending…";
            case "confirmed": return "Sent";
            case "rejected": return "Not delivered (Messenger refused it" + (code > 0 ? ", code " + code : "") + ")";
            case "unconfirmed": return "Not confirmed — check your phone";
            case "not_sent": return "Not delivered (" + notSentReason(reason) + ")";
            default: return "Not confirmed — check your phone";
        }
    }

    /** Whether a message ended this way for want of a connection, so that sending it again as itself may help. */
    static boolean sendGoesAgain(String state, String reason) {
        if ("unconfirmed".equals(state)) return true;
        if (!sendNotSent(state)) return false;
        switch (reason == null ? "" : reason) {
            case "not_online": case "not_connected": case "device_lookup_failed": case "device_lookup_timed_out":
            case "bundle_timed_out": case "connection_closed": case "transmit_failed": case "upload_failed":
            case "never_left": case "not_sent": return true;
            default: return false;
        }
    }

    /**
     * How far one of our saved messages got, in Messenger's words.
     *
     * @param seenBy the line naming who read it in a group, or null
     */
    static String reached(String seenBy, boolean seen, boolean delivered) {
        return seenBy != null ? seenBy : seen ? "Seen" : delivered ? "Delivered" : "Sent";
    }

    /** Plain words for a reason the session reports for a send that never left this phone. */
    static String notSentReason(String reason) {
        switch (reason == null ? "" : reason) {
            case "not_online": case "not_connected": return "encrypted chats are not connected";
            case "invalid_recipient": return "the recipient is not valid";
            case "invalid_text": return "the message is empty or too long";
            case "device_lookup_failed": case "device_lookup_timed_out": return "Messenger did not list the recipient's devices";
            case "no_devices": return "the recipient has no devices to send to";
            case "no_other_device": return "no other device to deliver to";
            case "bundle_unavailable": case "bundle_timed_out": case "bad_bundle": return "the recipient's keys could not be fetched";
            case "identity_changed": return "a device's security key changed; nothing was sent";
            case "upload_failed": return "attachment upload failed";
            case "cancelled": return "you cancelled it";
            case "set_incomplete": return "a photo sent with it couldn\u2019t be uploaded";
            case "encrypt_failed": return "the message could not be encrypted";
            case "storage": return "this phone could not save its encryption state";
            case "connection_closed": case "transmit_failed": return "the connection closed before it was sent";
            case "not_encrypted": return "this is not an encrypted chat";
            case "group_lookup_failed": case "group_lookup_timed_out": return "Messenger did not list the group's members";
            case "not_in_group": return "you are not in this group";
            case "not_one_to_one": case "thread_held": return "you cannot write in this chat";
            case "thread_blocked": return "you blocked this person";
            case "thread_changed": return "sending was turned off or the chat changed";
            case "never_left": return "the connection ended before it was sent";
            case "mention_changed": return "someone it mentions has left the chat";
            case "unknown_thread": return "this conversation is not known";
            case "unknown_message": return "that message is not saved in this chat";
            case "not_your_message": return "that is not your message to change";
            case "inbox_unavailable": return "the saved messages could not be opened";
            case "": return "unknown reason";
            default: return reason;
        }
    }

    static String explain(String error) {
        switch (error == null ? "" : error) {
            case "state_wrong_key":
                return "The saved encrypted-chat data can't be opened with this phone's key. It was left as it is. "
                        + "Logging out removes it.";
            case "state_corrupt": case "state_invalid": case "state_unsupported_version":
                return "The saved encrypted-chat data is damaged or from a newer version. It was left as it is. "
                        + "Logging out removes it.";
            case "state_wrong_account": return "The saved encrypted-chat data belongs to another account.";
            case "state_io": case "state_bad_input": return "The encrypted-chat data could not be read or written on this phone.";
            case "previous_attempt_incomplete":
                return "An earlier attempt to add this phone did not finish and may have created a device on your account. "
                        + "It will not be retried automatically. Check your Messenger devices, then log out here to start clean.";
            case "registration_uncertain":
                return "It is not known whether Messenger added this phone. It will not be retried automatically. "
                        + "Check your Messenger devices, then log out here to start clean.";
            case "registration_rejected": return "Messenger refused to add this phone. Nothing was changed.";
            case "registration_failed": return "Adding this phone failed before anything was created. You can try again.";
            case "account_mismatch": return "Messenger returned a different account than the saved session.";
            case "registration_not_persisted":
                return "This phone was added, but its keys could not be saved. Log out here, then remove the extra device in Messenger.";
            case "token_refresh": case "no_token": return "Messenger did not give this session an encrypted-chat token.";
            case "connect_failed": return "The encrypted-chat connection could not be opened.";
            case "storage": return "Encrypted messages could not be saved on this phone.";
            case "connection_lost": return "The encrypted-chat connection closed. Open this screen again to reconnect.";
            case "token_expired": return "The encrypted-chat token expired. Open this screen again to reconnect.";
            case "device_removed": return "Messenger no longer knows this phone as a device. Log out here to clear it.";
            case "logged_out": return "Messenger ended the encrypted-chat session.";
            case "closed": return "The encrypted-chat connection was closed.";
            case "http": case "thread": return "Encrypted chats could not start on this phone.";
            case "": return "Unknown reason.";
            default: return "Encrypted chats failed (" + error + ").";
        }
    }

    /** One line for a removal attempt at sign-out; see {@link NativeWebSession#signOutE2eeNative}. */
    static String removal(int code) {
        StringBuilder text = new StringBuilder();
        switch (code & 15) {
            case 0: break;
            case 1: text.append("This phone was removed from your Messenger devices."); break;
            case 2: text.append("This phone could not be removed from your Messenger devices because encrypted chats were not"
                    + " connected. Remove it in Messenger's device list."); break;
            case 3: text.append("Messenger refused to remove this phone from your devices. Remove it in Messenger's device list."); break;
            case 4: text.append("Messenger did not answer the request to remove this phone. It may still be listed in your Messenger"
                    + " devices."); break;
            default: text.append("The device removal ended in an unknown state."); break;
        }
        if ((code & 16) != 0) {
            if (text.length() > 0) text.append(' ');
            text.append("The encrypted-chat data on this phone could not be fully erased.");
        }
        return text.toString();
    }
}
