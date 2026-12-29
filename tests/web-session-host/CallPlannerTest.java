package org.messengpui.nativeapp;

import org.messengpui.nativeapp.CallPlanner.Snapshot;
import org.messengpui.nativeapp.CallPlanner.Step;

/** When a call rings, refreshes, ends and counts as missed. Synthetic tokens only. */
public final class CallPlannerTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static Snapshot ringing(String token, long until, String thread) {
        return new Snapshot(token, until, false, thread, true, null, false);
    }

    private static Snapshot quiet(String lastToken, boolean answered) {
        return new Snapshot(null, 0, false, null, true, lastToken, answered);
    }

    public static void main(String[] args) {
        // Offer, then terminate with no tap: one ring, then a missed call for that conversation.
        CallPlanner p = new CallPlanner();
        Step offer = p.plan(ringing("a", 50_000, null), 10_000);
        check(offer.ring != null && offer.ring.token.equals("a") && !offer.cancel && offer.missed == null, "offer rings");
        check(p.ringing(), "ringing while unhandled");
        check(p.plan(ringing("a", 50_000, null), 11_000).idle(), "a repeated offer changes nothing");
        Step named = p.plan(ringing("a", 50_000, "t1"), 12_000);
        check(named.ring != null && "t1".equals(named.ring.thread) && !named.cancel, "the conversation, once known, refreshes the alert");
        check(p.plan(ringing("a", 50_000, "t1"), 13_000).idle(), "no refresh once it is known");
        Step ended = p.plan(quiet("a", false), 20_000);
        check(ended.cancel && ended.missed != null && "t1".equals(ended.missed.thread) && !ended.missed.video, "terminate with no tap is missed");
        check(p.plan(quiet("a", false), 21_000).idle(), "missed once");
        check(!p.ringing(), "nothing ringing after");

        check("a".equals(ended.over), "says which call is over");

        // Offer, tap, then terminate: not missed.
        p = new CallPlanner();
        p.plan(ringing("b", 90_000, "t2"), 60_000);
        p.handled("b");
        check(!p.ringing(), "a tap stops the ring");
        Step tapped = p.plan(quiet("b", false), 65_000);
        check(tapped.cancel && tapped.missed == null, "offer, tap, terminate is not missed");

        // A call answered or rejected elsewhere is not missed.
        p = new CallPlanner();
        p.plan(ringing("c", 90_000, "t3"), 60_000);
        Step answered = p.plan(quiet("c", true), 62_000);
        check(answered.cancel && answered.missed == null, "answered elsewhere is not missed");
        // ...but an answer to some other call does not excuse this one.
        p = new CallPlanner();
        p.plan(ringing("c", 90_000, "t3"), 60_000);
        check(p.plan(quiet("zzz", true), 62_000).missed != null, "another call's answer does not count");

        // Timeout with the status still showing the call, and with it gone, both count as missed.
        p = new CallPlanner();
        p.plan(new Snapshot("d", 105_000, true, "t4", true, null, false), 60_000);
        Step timeout = p.plan(new Snapshot("d", 105_000, true, "t4", true, null, false), 105_000);
        check(timeout.cancel && timeout.missed != null && timeout.missed.video, "timeout is missed, and keeps video");

        // A terminate for a call never seen, a stale offer and an empty token change nothing (own echo never arrives).
        p = new CallPlanner();
        check(p.plan(quiet("x", false), 1_000).idle(), "terminate with no offer");
        check(p.plan(ringing("e", 900, null), 1_000).idle(), "an offer already past its window");
        check(p.plan(ringing("", 99_000, null), 1_000).idle(), "no token");

        // A call that ended is not rung again by a late repeat of its offer.
        p = new CallPlanner();
        p.plan(ringing("f", 90_000, null), 50_000);
        p.plan(quiet("f", false), 52_000);
        check(p.plan(ringing("f", 90_000, null), 53_000).idle(), "late repeat of an ended offer does not ring");

        // A new call ends the old one in the same poll: the old is missed and the new rings.
        p = new CallPlanner();
        p.plan(ringing("g", 90_000, "t5"), 50_000);
        Step next = p.plan(ringing("h", 95_000, "t6"), 51_000);
        check(next.cancel && next.missed != null && next.missed.token.equals("g") && next.ring != null && next.ring.token.equals("h"), "back-to-back calls");

        // A reconnect that hides the call is not an end until the window is over.
        p = new CallPlanner();
        p.plan(ringing("i", 90_000, "t7"), 50_000);
        check(p.plan(new Snapshot(null, 0, false, null, false, null, false), 55_000).idle(), "offline blip holds the call");
        check(new CallPlanner().plan(new Snapshot("g", 105_000, false, "t9", false, null, false), 60_000).ring != null, "an ordinary group rings without encrypted chats");
        Step lapsed = p.plan(new Snapshot(null, 0, false, null, false, null, false), 91_000);
        check(lapsed.cancel && lapsed.missed != null, "window over while offline");

        // A tap or dismiss for another call is ignored.
        p = new CallPlanner();
        p.plan(ringing("j", 90_000, "t8"), 50_000);
        p.handled("other");
        check(p.ringing() && p.plan(quiet("j", false), 52_000).missed != null, "a tap on another call does not count");

        p = new CallPlanner();
        Snapshot brief = new Snapshot(null, 0, false, null, true, "k", false, 59000, true);
        Step missed = p.plan(brief, 60_000);
        check(!missed.cancel && missed.ring == null && missed.missed != null && missed.missed.video,
                "call entirely between polls leaves a quiet video miss");
        check(p.plan(brief, 61_000).idle() && p.plan(ringing("k", 99000, "tk"), 62000).idle(),
                "one alert, no ring for a delayed copy");
        p = new CallPlanner();
        check(p.plan(brief, 70_000).idle(), "stale missed event ignored");
        check(p.plan(brief, 58_000).idle(), "future missed event ignored");
        check(p.plan(new Snapshot(null,0,false,null,true,"x",true,59000,false),60000).idle(),
                "short call answered elsewhere never missed");
        p.plan(ringing("first", 90000, "one"), 60000);
        p.plan(ringing("next", 93000, "two"), 65000);
        check(!p.handled("first") && p.ringing("next"), "stale notification cannot dismiss the new call");
        check(p.plan(ringing("first",90000,"one"),66000).idle() && p.ringing("next"), "late duplicate cannot end a newer call");
        check(p.handled("next") && !p.handled("next"), "only the first tap can hand off the call");
        p = new CallPlanner();
        p.plan(ringing("n", 90000, "one"), 60000);
        Step disconnected = p.plan(new Snapshot(null,0,false,null,false,"n",true,60100,false),61000);
        check(disconnected.cancel && disconnected.missed == null, "answer in the disconnecting pump ends the ring");

        System.out.println("CallPlannerTest: " + checks + " checks");
    }
}
