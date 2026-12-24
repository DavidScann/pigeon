package org.messengpui.nativeapp;

import java.util.Collections;
import java.util.HashMap;
import java.util.Map;

/**
 * Who is active, as far as this account was told, and the words for it. No Android types, so a host
 * test can drive it. Nothing here, or anywhere, tells anyone that the user is active.
 *
 * <p>Implementation choice: the words are the reference app's own; that the line stops after 23
 * hours is this client's.
 */
final class Presence {
    static final Presence NONE = new Presence(Collections.<String, long[]>emptyMap());
    static final String ACTIVE_NOW = "Active now", SPOKEN = ", active now";

    /** By chat or person: active until, and last active; both Unix milliseconds, 0 for none. */
    private final Map<String, long[]> known;

    private Presence(Map<String, long[]> known) { this.known = known; }

    /** @param triples id, active until and last active, as the native side lists them */
    static Presence of(String[] triples) {
        if (triples == null || triples.length < 3) return NONE;
        Map<String, long[]> known = new HashMap<>();
        for (int i = 0; i + 2 < triples.length; i += 3) {
            try {
                known.put(triples[i], new long[] {Long.parseLong(triples[i + 1]), Long.parseLong(triples[i + 2])});
            } catch (NumberFormatException malformed) { /* That one stays unknown. */ }
        }
        return new Presence(known);
    }

    boolean active(String id, long now) {
        long[] found = known.get(id);
        return found != null && found[0] > now;
    }

    /** Whether this is a group with somebody active, marked so by the native side. */
    boolean group(String id) {
        long[] found = known.get(id);
        return found != null && found[1] == -1;
    }

    /** "Active now", "Active 5 minutes ago", or empty when there is nothing to say. */
    String line(String id, long now) {
        long[] found = known.get(id);
        if (found == null) return "";
        if (found[0] > now) return ACTIVE_NOW;
        return found[1] > 0 ? ago(now - found[1]) : "";
    }

    /** 0 while active, the minutes since when that is under an hour, else -1. */
    int minutes(String id, long now) {
        long[] found = known.get(id);
        if (found == null) return -1;
        if (found[0] > now) return 0;
        long minutes = Math.max(1, (now - found[1]) / 60_000);
        return found[1] > 0 && minutes < 60 ? (int) minutes : -1;
    }

    /** What a chat's row adds to the name for {@link #minutes}. */
    static String spoken(int minutes) {
        return minutes < 0 ? "" : minutes == 0 ? SPOKEN : ", active " + minutes + (minutes == 1 ? " minute ago" : " minutes ago");
    }

    static String ago(long ms) {
        long minutes = Math.max(1, ms / 60_000);
        if (minutes < 60) return minutes == 1 ? "Active 1 minute ago" : "Active " + minutes + " minutes ago";
        long hours = minutes / 60;
        if (hours < 24) return hours == 1 ? "Active 1 hour ago" : "Active " + hours + " hours ago";
        return "";
    }

    /** Whether others may be asked about now: never in the background, and never while sparing. */
    static boolean mayAsk(boolean front, boolean connected, boolean dataSaver, boolean batterySaver) {
        return front && connected && !dataSaver && !batterySaver;
    }
}
