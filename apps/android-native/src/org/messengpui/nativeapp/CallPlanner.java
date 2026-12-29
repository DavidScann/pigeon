package org.messengpui.nativeapp;

import java.util.ArrayDeque;

/**
 * Decides what the call notifications should do from the encrypted client's live status, and
 * nothing else: no Android types and no network. It sees one {@link Snapshot} per status poll.
 *
 * <p>Implementation choices, not Messenger behavior: a call is "missed" when it ends (caller hung
 * up, its window passed) with no tap on one of its buttons and no sign that someone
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
        final long lastEndedAt;
        final boolean lastVideo;
        Snapshot(String token, long until, boolean video, String thread, boolean online, String lastToken, boolean lastAnswered) {
            this(token, until, video, thread, online, lastToken, lastAnswered, 0, false);
        }
        Snapshot(String token, long until, boolean video, String thread, boolean online, String lastToken,
                boolean lastAnswered, long lastEndedAt, boolean lastVideo) {
            this.token = token; this.until = until; this.video = video; this.thread = thread;
            this.online = online; this.lastToken = lastToken; this.lastAnswered = lastAnswered;
            this.lastEndedAt = lastEndedAt; this.lastVideo = lastVideo;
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
        /** The call that rings no more, with {@link #cancel}. */
        String over;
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

    private void remember(String token) {
        seen.addLast(token);
        while (seen.size() > SEEN) seen.removeFirst();
    }

    synchronized Step plan(Snapshot s, long now) {
        Step step = new Step();
        String active = s.token != null && !s.token.isEmpty() && s.until > now ? s.token : null;
        // A reconnecting client reports no call of an encrypted chat. Hold the ringing one until its own window is over.
        boolean endedCurrent = current != null && current.token.equals(s.lastToken);
        if (current != null && !s.online && now < current.until && !endedCurrent) return step;
        if (active != null && seen.contains(active) && current != null && !active.equals(current.token)
                && !endedCurrent && now < current.until) return step;
        if (active != null && active.equals(s.lastToken)) active = null;
        if (current != null && (active == null || !active.equals(current.token))) {
            Call ended = current;
            current = null;
            step.cancel = true;
            step.over = ended.token;
            boolean answered = ended.token.equals(s.lastToken) && s.lastAnswered;
            if (!ended.handled && !answered) step.missed = new Missed(ended.token, ended.video, ended.thread);
        }
        // Only a native completion paired with a fresh offer carries an end time.
        // A stale end or an unrelated termination must not manufacture a missed call.
        if (s.lastToken != null && !s.lastToken.isEmpty() && !seen.contains(s.lastToken)
                && s.lastEndedAt > 0 && s.lastEndedAt <= now && now - s.lastEndedAt <= 10_000) {
            remember(s.lastToken);
            if (!s.lastAnswered && step.missed == null) step.missed = new Missed(s.lastToken, s.lastVideo, null);
        }
        if (active != null) {
            if (current == null) {
                if (!seen.contains(active)) {
                    remember(active);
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

    /** The person answered, ignored or took this call to Messenger: it is not missed. */
    synchronized boolean handled(String token) {
        if (!ringing(token)) return false;
        current.handled = true;
        return true;
    }

    synchronized boolean ringing() { return current != null && !current.handled; }
    synchronized boolean ringing(String token) { return ringing() && current.token.equals(token); }
}
