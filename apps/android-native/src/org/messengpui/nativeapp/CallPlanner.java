package org.messengpui.nativeapp;

import java.util.ArrayDeque;

/**
 * Decides what the call notifications should do from the encrypted client's live status, and
 * nothing else: no Android types and no network. It sees one {@link Snapshot} per status poll.
 *
 * <p>Implementation choices, not Messenger behavior: a call is "missed" when it ends (caller hung
 * up, the 45 s window passed) with no tap on "Open Messenger" or "Dismiss" and no sign that someone
 * answered or rejected it; a repeated offer for a call already seen rings once; an offer that
 * arrives after its call ended does not ring again; a status with no call, or an own echo (which
 * the native side never reports), changes nothing.
 */
final class CallPlanner {
    private static final int SEEN = 16;

    /** One poll of the live status. {@code token} is null or empty when no call is ringing. */
    static final class Snapshot {
        final String token, thread, lastToken;
        final long until;
        final boolean video, online, lastAnswered;
        Snapshot(String token, long until, boolean video, String thread, boolean online, String lastToken, boolean lastAnswered) {
            this.token = token; this.until = until; this.video = video; this.thread = thread;
            this.online = online; this.lastToken = lastToken; this.lastAnswered = lastAnswered;
        }
    }

    /** A call to show, or to refresh once its conversation is known. */
    static final class Ring {
        final String token, thread;
        final boolean video;
        final long until;
        Ring(String token, long until, boolean video, String thread) {
            this.token = token; this.until = until; this.video = video; this.thread = thread;
        }
    }

    static final class Missed {
        final String token, thread;
        final boolean video;
        Missed(String token, boolean video, String thread) { this.token = token; this.video = video; this.thread = thread; }
    }

    /** What to do now. All fields are independent: a call can end and the next one start in one poll. */
    static final class Step {
        /** True when the ringing notification must be taken down. */
        boolean cancel;
        Ring ring;
        Missed missed;
        boolean idle() { return !cancel && ring == null && missed == null; }
    }

    private static final class Call {
        final String token;
        final long until;
        final boolean video;
        String thread;
        boolean handled;
        Call(String token, long until, boolean video, String thread) {
            this.token = token; this.until = until; this.video = video; this.thread = thread;
        }
    }

    private Call current;
    private final ArrayDeque<String> seen = new ArrayDeque<>();

    synchronized Step plan(Snapshot s, long now) {
        Step step = new Step();
        String active = s.token != null && !s.token.isEmpty() && s.until > now && s.online ? s.token : null;
        // A reconnecting client reports no call. Hold the ringing one until its own window is over.
        if (current != null && !s.online && now < current.until) return step;
        if (current != null && (active == null || !active.equals(current.token))) {
            Call ended = current;
            current = null;
            step.cancel = true;
            boolean answered = ended.token.equals(s.lastToken) && s.lastAnswered;
            if (!ended.handled && !answered) step.missed = new Missed(ended.token, ended.video, ended.thread);
        }
        if (active != null) {
            if (current == null) {
                if (!seen.contains(active)) {
                    seen.addLast(active);
                    while (seen.size() > SEEN) seen.removeFirst();
                    current = new Call(active, s.until, s.video, s.thread);
                    step.ring = new Ring(active, s.until, s.video, s.thread);
                }
            } else if (current.thread == null && s.thread != null) {
                current.thread = s.thread;
                if (!current.handled) step.ring = new Ring(current.token, current.until, current.video, current.thread);
            }
        }
        return step;
    }

    /** The person tapped "Open Messenger" or "Dismiss" for this call: it is not missed. */
    synchronized void handled(String token) {
        if (current != null && current.token.equals(token)) current.handled = true;
    }

    synchronized boolean ringing() { return current != null && !current.handled; }
}
