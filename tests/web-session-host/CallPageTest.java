package org.messengpui.nativeapp;

import org.json.JSONObject;

/** The address a call is opened at, and what a reading of Meta's call page means. */
public final class CallPageTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static String page(boolean start, boolean end, boolean redial, boolean muted, boolean on, String text) throws Exception {
        return new JSONObject().put("start", start).put("end", end).put("redial", redial).put("muted", muted)
                .put("on", on).put("text", text).toString();
    }

    private static void phase(String json, CallPage.Phase was, CallPage.Phase now, String label) {
        check(CallPage.read(json, was).phase == now, label);
    }

    public static void main(String[] args) throws Exception {
        CallPage page = new CallPage("100000000000002", false, 77, "abc");
        check(page.url.startsWith("https://www.facebook.com/groupcall/ROOM:/?call_id=77&has_video=false&"), "a voice call");
        for (String part : new String[]{"&is_e2ee_mandated=true", "&nonce=abc", "&peer_id=100000000000002", "&thread_type=15",
                "&users_to_ring%5B0%5D=100000000000002", "&locale=en_US"})
            check((page.url + "&").contains(part + "&"), "address has " + part);
        check(new CallPage("2", true).url.contains("&has_video=true&initialize_video=true&"), "a video call");
        CallPage.Reading seen = CallPage.read("{\"end\":true,\"on\":true,\"camera\":true,\"video\":{\"theirs\":true,\"mine\":false}}", CallPage.Phase.CALLING);
        check(seen.camera && !seen.cameraReady && seen.theirs && !seen.mine && seen.phase == CallPage.Phase.TALKING, "what there is to see");
        CallPage.Reading dark = CallPage.read("{\"end\":true,\"cameraReady\":true,\"video\":{}}", CallPage.Phase.TALKING);
        check(!dark.camera && dark.cameraReady && !dark.theirs && !dark.mine && !dark.rings, "a voice call that can show more");
        check(CallPage.tap(CallPage.Tap.CAMERA_ON).contains("/^turn on video$/i") && CallPage.tap(CallPage.Tap.CAMERA_OFF).contains("/^turn off video$/i"), "the camera's button");
        check(page.before().contains("'isE2eeMandated',JSON.stringify({'abc':'true'})")
                && page.before().indexOf("setItem") < page.before().indexOf(page.url), "marked encrypted before it opens");
        String listens = CallPage.listens("1", "2");
        check(listens.contains("x-dgw-uuid=1&") && listens.contains("t.indexOf('2')<0"), "it listens for one person, on this account");
        boolean stranger = false;
        try { CallPage.listens("1", "2'"); } catch (IllegalArgumentException expected) { stranger = true; }
        check(stranger, "nothing but digits gets into the listening page");
        String frame = "\"" + "Dw+/".repeat(40) + "=\"";
        check(("window.pigeonRing&&window.pigeonRing(" + frame + ")").equals(CallPage.ring(frame)), "a ring is handed on");
        for (String none : new String[]{null, "null", "\"\"", "\"Dw==\"", "\"" + "Dw+/".repeat(40) + "\");alert(\"\""})
            check(CallPage.ring(none) == null, "no ring: " + none);
        check(CallPage.rings("2").equals("https://www.facebook.com/messages/e2ee/t/2/?locale=en_US"), "where a call rings");
        CallPage.Reading ring = CallPage.read("{\"rings\":true}", CallPage.Phase.OPENING);
        check(ring.rings && ring.phase == CallPage.Phase.OPENING && !ring.start, "a ringing page waits for the answer");
        check(CallPage.tap(CallPage.Tap.ACCEPT).contains("r(/^accept$/i)") && CallPage.tap(CallPage.Tap.DECLINE).contains("r(/^decline$/i)"),
                "answered and declined in a dialog only");
        CallPage one = new CallPage("2", false), other = new CallPage("2", false);
        check(!one.nonce.equals(other.nonce) && !one.url.equals(other.url), "every call is its own");
        for (String bad : new String[]{null, "", "2&x=1", "2');alert('", "-2"}) {
            boolean refused = false;
            try { new CallPage(bad, false); } catch (IllegalArgumentException expected) { refused = true; }
            check(refused, "refused: " + bad);
        }

        CallPage.Phase opening = CallPage.Phase.OPENING, calling = CallPage.Phase.CALLING, talking = CallPage.Phase.TALKING,
                ended = CallPage.Phase.ENDED;
        CallPage.Reading ready = CallPage.read(page(true, false, false, false, false, "Ready to call?"), opening);
        check(ready.phase == opening && ready.start, "ready to start");
        check(!CallPage.read(page(true, false, false, false, false, ""), calling).start, "started once only");
        for (String nothing : new String[]{null, "null", "", "[]"}) phase(nothing, calling, calling, "no reading changes nothing: " + nothing);
        phase(page(false, false, false, false, false, ""), opening, opening, "still loading");
        phase(page(false, true, false, false, false, "Calling…"), opening, calling, "ringing");
        phase(page(false, true, false, false, true, ""), calling, talking, "answered");
        phase(page(false, true, false, false, false, "Reconnecting"), talking, talking, "a lost connection is still the call");
        phase(page(false, false, false, false, false, ""), talking, talking, "hidden buttons are still the call");
        phase(page(false, false, true, false, false, "Call ended"), talking, ended, "over");
        phase(page(false, true, false, false, true, ""), ended, ended, "over stays over");
        check(CallPage.read(page(false, true, false, true, true, ""), talking).muted, "muted");
        check("No answer".equals(CallPage.read(page(false, false, true, false, false, "Name\nNo answer\nRedial"), calling).reason), "no answer");
        check(CallPage.read(page(false, false, true, false, false, "Name\nCall ended"), talking).reason == null, "no reason");
        check("Couldn’t start the call".equals(CallPage.read(page(false, false, true, false, false, "Name\n\nRedial"), opening).reason), "never rang");
        check("In another call".equals(CallPage.read(page(false, false, true, false, false, "Name is in another call"), calling).reason), "busy");

        check(CallPage.tap(CallPage.Tap.MUTE).contains("/^mute mic.*$/i") && CallPage.tap(CallPage.Tap.UNMUTE).contains("/^unmute mic.*$/i"),
                "mute and unmute are told apart");
        check(CallPage.length(-5).equals("0:00") && CallPage.length(65_000).equals("1:05") && CallPage.length(3_600_000).equals("1:00:00"), "length");
        System.out.println("CallPageTest: " + checks + " checks");
    }
}
