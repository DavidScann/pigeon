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
    enum Tap { START, END, MUTE, UNMUTE, CAMERA_ON, CAMERA_OFF, ACCEPT, DECLINE }

    static final class Reading {
        final Phase phase;
        final boolean start, muted;
        /** Whether the page rings, with a button to accept. */
        boolean rings;
        /** Whether the page's camera is on, and whether it can be turned on. */
        boolean camera, cameraReady;
        /** Whether there is a picture of the other person, and one of this side. */
        boolean theirs, mine;
        /** Whether nothing gets through for now. */
        boolean cut;
        /** Who else is in the call of a group, as {@code NativeCallLine.peopleNative} has them, or null. */
        String[] people;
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
    CallPage(String peer, boolean video) { this(peer, video, 1 + (RANDOM.nextLong() >>> 11), Long.toHexString(RANDOM.nextLong() | Long.MIN_VALUE)); }

    CallPage(String peer, boolean video, long call, String nonce) {
        if (CallHandoff.links(peer).isEmpty()) throw new IllegalArgumentException("Not an account");
        this.nonce = nonce;
        url = HOME + "groupcall/ROOM:/?call_id=" + call + "&has_video=" + video + "&initialize_video=" + video + "&is_e2ee_mandated=true&nonce=" + nonce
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

    /**
     * A page of our own that hears the call ring, opened beside {@link #rings} and gone once it has. Meta says a ring
     * at once, again after five seconds, and then not for long: its own page is often not up in time for either.
     * What was heard waits in {@code heard}, asked for with {@link #HEARD} and handed on with {@link #ring}.
     *
     * <p>The gateway greets with one byte, is told that nothing special is wanted, and says yes. A ring is a data
     * frame (13) with the caller's offer in it. It is not confirmed here, since it is Meta's page that takes it; so
     * the frame is freed of the bit that asks for that.
     */
    static String listens(String account, String peer) {
        if (CallHandoff.links(account).isEmpty() || CallHandoff.links(peer).isEmpty()) throw new IllegalArgumentException("Not an account");
        return "<!DOCTYPE html><script>window.heard='';(function(){"
                + "var s=new WebSocket('wss://gateway.facebook.com/ws/rpsignaling?x-dgw-appid=2220391788200892&x-dgw-appversion=0"
                + "&x-dgw-authtype=1%3A0&x-dgw-version=5&x-dgw-uuid=" + account + "&x-dgw-tier=prod&x-dgw-loggingid='+crypto.randomUUID()+'"
                + "&x-dgw-deviceid='+crypto.randomUUID()+'&x-dgw-app-stream-group=group1&x-dgw-app-useUnifiedStream=true'),met=false;"
                + "s.binaryType='arraybuffer';s.onmessage=function(e){"
                + "if(!met){met=true;s.send(new Uint8Array([15,0,0,2,0,0,123,125]));return}"
                + "var b=new Uint8Array(e.data),t='';b.forEach(function(c){t+=String.fromCharCode(c)});"
                + "if(b[0]!==13||t.indexOf('" + peer + "')<0||t.indexOf('a=group:BUNDLE')<0)return;"
                + "window.heard=btoa(t.slice(0,7)+String.fromCharCode(b[7]&127)+t.slice(8));s.close()}})()</script>";
    }

    static final String HEARD = "window.heard||''";

    /** Run in {@link #rings} before its own scripts: finds its connection, for {@link #ring}. */
    static final String HEARS = "(function(){if(window.pigeonRing)return;var Own=window.WebSocket,at=null,ready=false,had=false,kept='';"
            + "if(!Own)return;var give=function(){if(!kept||!ready||had)return;had=true;"
            + "at.dispatchEvent(new MessageEvent('message',{data:Uint8Array.from(atob(kept),function(c){return c.charCodeAt(0)}).buffer}))};"
            + "window.pigeonRing=function(ring){kept=ring;give()};"
            + "window.WebSocket=new Proxy(Own,{construct:function(t,a){var s=new t(a[0],...a.slice(1));"
            + "if(String(a[0]).indexOf('/ws/rpsignaling')>0){at=s;ready=false;var n=0;s.addEventListener('message',function(e){"
            // The page got one itself: another would only ring twice.
            + "if(e.data&&e.data.byteLength>1000)had=true;"
            + "if(++n===2){ready=true;setTimeout(give,100)}})}return s}})})()";

    /** Hands on what {@link #HEARD} gave, as evaluated, or null when that was nothing. */
    static String ring(String heard) {
        if (heard == null || !heard.matches("\"[A-Za-z0-9+/]{100,}={0,2}\"")) return null;
        return "window.pigeonRing&&window.pigeonRing(" + heard + ")";
    }

    private static final String BUTTONS = "var b=[].slice.call(document.querySelectorAll('[role=button],button')),"
            + "f=function(r){return b.find(function(e){return r.test((e.getAttribute('aria-label')||e.innerText||'').trim())})},"
            // Only those of a dialog: a chat of its own can have "Accept" too.
            + "r=function(x){return b.find(function(e){return e.closest('[role=dialog],[role=alertdialog]')"
            + "&&x.test((e.getAttribute('aria-label')||e.innerText||'').trim())})};";

    /** What the page shows now, for {@link #read}. */
    static final String LOOK = "(function(){" + BUTTONS + "return{start:!!f(/^(start|join) call$/i),end:!!f(/^(end|leave) call$/i),"
            + "redial:!!f(/^redial$/i),muted:!!f(/^unmute mic/i),camera:!!f(/^turn off video$/i),cameraReady:!!f(/^turn on video$/i),rings:!!r(/^accept$/i),"
            + "on:(window.pigeonCalls||[]).some(function(c){return c.connectionState==='connected'}),"
            + "text:document.body?document.body.innerText.slice(0,400):'',video:window.pigeonVideo?pigeonVideo.look():{}}})()";

    static String tap(Tap what) {
        boolean ring = what == Tap.ACCEPT || what == Tap.DECLINE;
        String label = what == Tap.START ? "(start|join) call" : what == Tap.END ? "(end|leave) call" : what == Tap.MUTE ? "mute mic.*"
                : what == Tap.UNMUTE ? "unmute mic.*" : what == Tap.CAMERA_ON ? "turn on video" : what == Tap.CAMERA_OFF ? "turn off video"
                : what == Tap.ACCEPT ? "accept" : "decline";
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
        boolean on = page.optBoolean("end");
        Reading now = on ? new Reading(page.optBoolean("on") || was == Phase.TALKING ? Phase.TALKING : Phase.CALLING, false, muted, null)
                : new Reading(was, was == Phase.OPENING && page.optBoolean("start"), muted, null);
        now.rings = !on && page.optBoolean("rings");
        now.camera = page.optBoolean("camera");
        now.cameraReady = page.optBoolean("cameraReady");
        JSONObject video = page.optJSONObject("video");
        now.theirs = video != null && video.optBoolean("theirs");
        now.mine = video != null && video.optBoolean("mine");
        return now;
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
