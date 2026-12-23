package org.messengpui.nativeapp;

import java.nio.charset.StandardCharsets;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;

/**
 * The one attempt to send a reply typed in a notification. It goes through {@link NativeSendFlow}, so
 * the route check and the request bookkeeping are the composer's. Nothing here waits for a session,
 * queues a reply for later or sends one again. No Android types; all calls come from one thread.
 */
final class ReplyOutbox {
    /** The composer's limit, in UTF-8 bytes. */
    static final int MAX_BYTES = 20_000;
    /** After this long without an answer, whether the reply arrived is unknown. */
    static final long WAIT_MS = 90_000;

    /** KEPT is FAILED with the text now in the chat as its draft. Saved by position: add at the end. */
    enum Result {
        SENDING, SENT, FAILED, UNKNOWN, KEPT;
        /** Nothing arrived, so the person may write another reply. */
        boolean notSent() { return this == FAILED || this == KEPT; }
    }

    interface Port {
        /** A sender on the running session of this account, or null without one. Its thread check
         * must answer before returning. */
        NativeSendFlow.Sender sender(String account);
        boolean previews(String account);
        /** See {@link #protectedReply}. */
        boolean protectedNow();
        /** App lock is on: a reply typed in a notification cannot pass it, so none is sent. */
        default boolean appLock() { return false; }
        boolean leftGroup(String account, String thread);
        /** Changes the chat's saved draft from exactly one text to another, and nothing else.
         * False when it held something else, is open on screen, or could not be saved. */
        boolean draft(String account, String thread, String from, String to);
        /** Puts the reply's progress on the chat's notification. */
        void show(String account, String thread, String token, Result result, String text);
        /** The same action arrived again: show the chat as it stands. */
        void repeated(String account, String thread);
        long now();
    }

    private static final class Pending {
        final NativeSendFlow flow;
        final String account, thread, text;
        final long started;
        /** A reaction, which is no text: nothing about it is ever kept as a draft. */
        final boolean reaction;
        Pending(NativeSendFlow flow, String account, String thread, String text, long started, boolean reaction) {
            this.flow = flow;
            this.account = account;
            this.thread = thread;
            this.text = text;
            this.started = started;
            this.reaction = reaction;
        }
    }

    private final ReplyLedger ledger;
    private final Port port;
    private final Map<String,Pending> pending = new LinkedHashMap<>();
    private final Set<String> running;

    /** @param running filled with the tokens this process is still sending; safe to read elsewhere */
    ReplyOutbox(ReplyLedger ledger, Port port, Set<String> running) {
        this.ledger = ledger;
        this.port = port;
        this.running = running;
    }

    /** Without authentication of the action itself (before Android 12), a locked device cannot reply. */
    static boolean protectedReply(int sdk, boolean locked) { return sdk >= 31 || !locked; }

    /** Whether a chat's notification offers Reply: only when the composer could send into it now. */
    static boolean offered(boolean allowSend, boolean previews, int sdk, boolean locked,
            NativeSendFlow.Kind route, boolean online, boolean leftGroup) {
        return allowSend && previews && protectedReply(sdk, locked) && route != null && route.sends()
                && online && !leftGroup;
    }

    boolean busy() { return !pending.isEmpty(); }

    void submit(String token, String account, String thread, String text) {
        attempt(token, account, thread, text, null);
    }

    /**
     * Like: the reaction on {@code message} where the chat's route takes it, else {@code text} sent as a reply.
     * The reply is tried only when the reaction queued nothing, so at most one of the two ever leaves.
     *
     * @param message the message the notification shows last, or null when it shows none to react to
     */
    void like(String token, String account, String thread, String message, String text) {
        attempt(token, account, thread, text, message);
    }

    private void attempt(String token, String account, String thread, String text, String message) {
        if (token == null || token.isEmpty() || account == null || thread == null || thread.isEmpty()) return;
        // Marked before the claim is on disk, so a concurrent look for unfinished claims skips it.
        boolean added = running.add(token);
        ReplyLedger.Claim claim = ledger.claim(token, thread);
        if (claim == ReplyLedger.Claim.SEEN) {
            if (added) running.remove(token);
            port.repeated(account, thread);
            return;
        }
        NativeSendFlow flow = claim == ReplyLedger.Claim.NEW ? ready(account, thread, text) : null;
        if (flow == null) {
            finish(token, account, thread, Result.FAILED, text, false);
            return;
        }
        port.show(account, thread, token, Result.SENDING, text);
        boolean accepted, reaction = false;
        try {
            reaction = message != null && !message.isEmpty();
            accepted = reaction && flow.submitReaction(thread, message, text);
            if (!accepted) {
                reaction = false;
                accepted = flow.submit(text);
            }
        } catch (RuntimeException | LinkageError broken) {
            // It may or may not have been handed over.
            finish(token, account, thread, Result.UNKNOWN, text, reaction);
            return;
        }
        if (accepted) pending.put(token, new Pending(flow, account, thread, text, port.now(), reaction));
        else finish(token, account, thread, Result.FAILED, text, false);
    }

    private static boolean sendable(String text) {
        return text != null && !text.trim().isEmpty() && text.getBytes(StandardCharsets.UTF_8).length <= MAX_BYTES;
    }

    /** A flow that can send into the chat now, or null. Nothing has left at this point. */
    private NativeSendFlow ready(String account, String thread, String text) {
        if (!sendable(text)) return null;
        for (Pending other : pending.values())
            if (other.account.equals(account) && other.thread.equals(thread)) return null;
        try {
            if (port.appLock() || !port.protectedNow() || !port.previews(account)) return null;
            NativeSendFlow.Sender sender = port.sender(account);
            if (sender == null || !sender.allowed() || port.leftGroup(account, thread)) return null;
            NativeSendFlow flow = new NativeSendFlow(sender, null);
            flow.open(thread);
            return flow.canSend() ? flow : null;
        } catch (RuntimeException | LinkageError unavailable) {
            return null;
        }
    }

    /** Looks for news about the replies in flight. */
    void tick() { settle(false); }

    /** The session is going away: what it has not answered stays unanswered. */
    void abandon() { settle(true); }

    private void settle(boolean ending) {
        for (Iterator<Map.Entry<String,Pending>> entries = pending.entrySet().iterator(); entries.hasNext();) {
            Map.Entry<String,Pending> entry = entries.next();
            Pending item = entry.getValue();
            Result result = null;
            try {
                item.flow.refresh();
                if (!item.flow.sending())
                    result = item.flow.confirmed() ? Result.SENT : item.flow.unknown() ? Result.UNKNOWN : Result.FAILED;
            } catch (RuntimeException | LinkageError broken) {
                result = Result.UNKNOWN;
            }
            if (result == null && (ending || port.now() - item.started >= WAIT_MS)) result = Result.UNKNOWN;
            if (result == null) continue;
            entries.remove();
            finish(entry.getKey(), item.account, item.thread, result, item.text, item.reaction);
        }
    }

    private void finish(String token, String account, String thread, Result result, String text,
            boolean reaction) {
        try {
            if (reaction) {
                // Neither kept as a draft nor taken out of one.
            } else if (result == Result.FAILED && sendable(text) && port.protectedNow()) {
                // The next thing to do is open the chat, which removes the notification and the text in it.
                if (port.draft(account, thread, "", text)) result = Result.KEPT;
            } else if (result == Result.SENT) {
                // An earlier try may have left these words as a draft. Sent now, they must not be sent again.
                port.draft(account, thread, text, "");
            }
        } catch (RuntimeException | LinkageError unavailable) {
            // The notification still shows the text.
        }
        port.show(account, thread, token, result, text);
        ledger.done(token);
        running.remove(token);
    }

    /** Sign-out: nothing about the old account is shown again. */
    void forget() {
        pending.clear();
        running.clear();
    }
}
