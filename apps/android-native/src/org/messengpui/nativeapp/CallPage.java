package org.messengpui.nativeapp;

import java.security.SecureRandom;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Meta's web call page, which carries a call behind {@link CallActivity}: its address, the script that reads
 * and works its buttons, and what a reading means. No Android types.
 *
 * <p>The page itself sets up, encrypts and ends the call. Its texts are asked for in English, since its
 * buttons are known by their labels only.
 */
final class CallPage {
    static final String HOME = "https://www.facebook.com/";

    /** In the order of a call. Only the first three can follow one another more than once. */
    enum Phase { OPENING, CALLING, TALKING, ENDED }

    /** Meta's page asks for a tap before it calls; the tap on the call button was that. */
    enum Tap { START, END, MUTE, UNMUTE, ACCEPT, DECLINE }

    static final class Reading {
        final Phase phase;
        final boolean start, muted;
        /** Whether the page rings, with a button to accept. */
        boolean rings;
        /** Why it ended, in the page's own words, or null. */
        final String reason;
        Reading(Phase phase, boolean start, boolean muted, String reason) {
            this.phase = phase; this.start = start; this.muted = muted; this.reason = reason;
        }
    }

    private static final SecureRandom RANDOM = new SecureRandom();

    /** One call. The page and what it keeps in the browser are tied together by the nonce. */
    final String url, nonce;

    /** @param peer the other person of an encrypted chat, in plain digits */
    CallPage(String peer) { this(peer, 1 + (RANDOM.nextLong() >>> 11), Long.toHexString(RANDOM.nextLong() | Long.MIN_VALUE)); }

    CallPage(String peer, long call, String nonce) {
        if (CallHandoff.links(peer).isEmpty()) throw new IllegalArgumentException("Not an account");
        this.nonce = nonce;
        url = HOME + "groupcall/ROOM:/?call_id=" + call + "&has_video=false&initialize_video=false&is_e2ee_mandated=true&nonce=" + nonce
                + "&peer_id=" + peer + "&referrer_context=zenon_precall&thread_type=15&use_joining_context=true"
                + "&users_to_ring%5B0%5D=" + peer + "&locale=en_US";
    }

    /**
     * Messenger's own page, where a call rings. It answers: it tells the caller so and opens the call page itself, to
     * which it hands what the caller sent. A call page opened from here is alone, while the caller's phone waits.
     */
    static String rings(String peer) { return HOME + "messages/e2ee/t/" + peer + "/?locale=en_US"; }

    /**
     * A page of our own at Meta's address, which goes on to the call. Messenger notes that a call is encrypted before
     * it opens one, and the server refuses a call where the page knows nothing of it.
     */
    String before() {
        return "<!DOCTYPE html><body bgcolor=black><script>localStorage.setItem('isE2eeMandated',JSON.stringify({'" + nonce
                + "':'true'}));location.replace('" + url + "')</script>";
    }

    /** Run once in each page: remembers its connections, whose state no language changes. */
    static final String WATCH = "(function(){if(window.pigeonCalls)return;var all=window.pigeonCalls=[],Own=window.RTCPeerConnection;"
            + "if(!Own)return;var Kept=function(a,b){var c=new Own(a,b);all.push(c);return c};"
            + "Kept.prototype=Own.prototype;Object.setPrototypeOf(Kept,Own);window.RTCPeerConnection=Kept})()";

    private static final String BUTTONS = "var b=[].slice.call(document.querySelectorAll('[role=button],button')),"
            + "f=function(r){return b.find(function(e){return r.test((e.getAttribute('aria-label')||e.innerText||'').trim())})},"
            // Only those of a dialog: a chat of its own can have "Accept" too.
            + "r=function(x){return b.find(function(e){return e.closest('[role=dialog],[role=alertdialog]')"
            + "&&x.test((e.getAttribute('aria-label')||e.innerText||'').trim())})};";

    /** What the page shows now, for {@link #read}. */
    static final String LOOK = "(function(){" + BUTTONS + "return{start:!!f(/^(start|join) call$/i),end:!!f(/^(end|leave) call$/i),"
            + "redial:!!f(/^redial$/i),muted:!!f(/^unmute mic/i),rings:!!r(/^accept$/i),"
            + "on:(window.pigeonCalls||[]).some(function(c){return c.connectionState==='connected'}),"
            + "text:document.body?document.body.innerText.slice(0,400):''}})()";

    static String tap(Tap what) {
        boolean ring = what == Tap.ACCEPT || what == Tap.DECLINE;
        String label = what == Tap.START ? "(start|join) call" : what == Tap.END ? "(end|leave) call" : what == Tap.MUTE ? "mute mic.*"
                : what == Tap.UNMUTE ? "unmute mic.*" : what == Tap.ACCEPT ? "accept" : "decline";
        return "(function(){" + BUTTONS + "var e=" + (ring ? "r" : "f") + "(/^" + label + "$/i);if(e)e.click();return !!e})()";
    }

    /** @param was the phase so far: a call that has begun is never opening again */
    static Reading read(String json, Phase was) {
        JSONObject page;
        try { page = new JSONObject(json); } catch (JSONException | NullPointerException none) { return new Reading(was, false, false, null); }
        boolean muted = page.optBoolean("muted");
        if (was == Phase.ENDED || page.optBoolean("redial")) {
            String reason = reason(page.optString("text"));
            // It never rang, and the page doesn't say so.
            return new Reading(Phase.ENDED, false, muted, reason == null && was == Phase.OPENING ? "Couldn’t start the call" : reason);
        }
        if (page.optBoolean("end")) return new Reading(page.optBoolean("on") ? Phase.TALKING
                : was == Phase.TALKING ? Phase.TALKING : Phase.CALLING, false, muted, null);
        Reading waits = new Reading(was, was == Phase.OPENING && page.optBoolean("start"), muted, null);
        waits.rings = page.optBoolean("rings");
        return waits;
    }

    private static String reason(String text) {
        for (String line : text.split("\n")) {
            line = line.trim();
            if (line.equalsIgnoreCase("No answer")) return "No answer";
            if (line.toLowerCase(java.util.Locale.ROOT).contains("in another call")) return "In another call";
        }
        return null;
    }

    /** Minutes and seconds, with hours only when there are any. */
    static String length(long millis) {
        long s = Math.max(0, millis / 1000);
        return s < 3600 ? String.format(java.util.Locale.ROOT, "%d:%02d", s / 60, s % 60)
                : String.format(java.util.Locale.ROOT, "%d:%02d:%02d", s / 3600, s / 60 % 60, s % 60);
    }
}
