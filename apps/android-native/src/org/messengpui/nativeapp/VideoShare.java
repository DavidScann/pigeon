package org.messengpui.nativeapp;

import java.io.IOException;

/**
 * One video offered to several chats. A chat that takes it as it is gets it as it is; for the others it is made
 * smaller once for each limit, the first time such a chat is pressed, and never again, whether that worked or not.
 * No Android types, host-tested.
 *
 * <p>{@link #make} runs on a worker; {@link #release} may come from any thread while it does.
 */
final class VideoShare {
    interface Convert {
        VideoMaker.Result make(long limit) throws IOException;
    }

    /** What the source is, or null when it could not be read. */
    private final VideoRules.Facts facts;
    /** The length of the picked file. */
    private final long original;
    /** Whether the file itself is held, to be sent as it is where a chat takes that. */
    private final boolean held;
    private final boolean toneMaps;
    private final VideoMaker.Result[] made = new VideoMaker.Result[2];
    private final VideoRules.Refused[] refused = new VideoRules.Refused[2];
    private boolean released;

    VideoShare(VideoRules.Facts facts, long original, boolean held, boolean toneMaps) {
        this.facts = facts;
        this.original = original;
        this.held = held;
        this.toneMaps = toneMaps;
    }

    long original() { return original; }

    boolean asItIs(boolean encrypted) { return held && original <= LargeAttachment.limit(encrypted); }

    /** Why a chat of this kind can never take it, or null. */
    String cannot(boolean encrypted) {
        if (asItIs(encrypted)) return null;
        synchronized (this) {
            if (refused[slot(encrypted)] != null) return refused[slot(encrypted)].getMessage();
        }
        if (facts == null) return VideoRules.UNREADABLE;
        try {
            VideoRules.plan(facts, LargeAttachment.limit(encrypted), toneMaps);
            return null;
        } catch (VideoRules.Refused no) { return no.getMessage(); }
    }

    private static int slot(boolean encrypted) { return encrypted ? 1 : 0; }

    /** What will be done, said before any chat is pressed; null when every chat gets it as it is or none can. */
    String said() {
        String plain = expected(false), encrypted = expected(true);
        if (plain == null) return encrypted;
        String without = "For chats without end-to-end encryption: " + Character.toLowerCase(plain.charAt(0))
                + plain.substring(1);
        if (encrypted == null) return asItIs(true) ? without : plain;
        return encrypted.equals(plain) ? plain : encrypted + " " + without;
    }

    private String expected(boolean encrypted) {
        if (asItIs(encrypted) || facts == null) return null;
        try {
            return VideoRules.expected(facts, VideoRules.plan(facts, LargeAttachment.limit(encrypted), toneMaps)
                    .get(0), original, LargeAttachment.limit(encrypted));
        } catch (VideoRules.Refused no) { return null; }
    }

    /**
     * The video for a chat of this kind, made the first time it is asked for. The share keeps holding it. Null
     * once released. One that was given up may be asked for again.
     */
    VideoMaker.Result make(boolean encrypted, Convert convert) throws IOException {
        int slot = slot(encrypted);
        synchronized (this) {
            if (released) return null;
            if (refused[slot] != null) throw refused[slot];
            if (made[slot] != null) return made[slot];
        }
        VideoMaker.Result result;
        try { result = convert.make(LargeAttachment.limit(encrypted)); }
        catch (VideoRules.Refused no) {
            synchronized (this) { refused[slot] = no; }
            throw no;
        }
        synchronized (this) {
            if (released) {
                result.data.release();
                return null;
            }
            made[slot] = result;
        }
        return result;
    }

    synchronized void release() {
        released = true;
        for (int i = 0; i < made.length; i++) {
            if (made[i] != null) made[i].data.release();
            made[i] = null;
        }
    }
}
