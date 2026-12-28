package org.messengpui.nativeapp;

import android.content.Context;
import android.view.ViewGroup;

/**
 * What carries the one call of the process of calls, behind {@link CallActivity}: this app itself
 * ({@link CallDirect}), or Meta's call page ({@link CallBrowser}).
 */
abstract class CallCarrier {
    interface Listener {
        /** How the call is now. */
        void read(CallPage.Reading now);
        void over(String why);
    }

    /** What to do once another device of this account has taken the call that rings, or null. Runs once at most. */
    static Runnable elsewhere;

    /** One at a time, and none after it in the same process: what a browser holds in memory goes with that. */
    private static CallCarrier only;

    final String peer;
    final boolean incoming;

    CallCarrier(String peer, boolean incoming) {
        this.peer = peer;
        this.incoming = incoming;
    }

    /** What carries the call, begun if it was not yet. Null if there can be none. */
    static CallCarrier open(Context context, String account, String peer, boolean incoming, boolean video) {
        if (only != null) return only.closed() || !only.peer.equals(peer) || only.incoming != incoming ? null : only;
        Context app = context.getApplicationContext();
        return only = incoming && !video ? new CallDirect(app, account, peer) : CallBrowser.open(app, account, peer, incoming, video);
    }

    /** Whether one was opened and no screen has taken it. */
    static boolean unused() { return only != null && !only.taken(); }

    /** Tells the caller no, then runs {@code done}. False when there is nothing to decline. */
    static boolean decline(Runnable done) { return only != null && only.incoming && !only.closed() && only.refuse(done); }

    /** Another device has the call: it is over here, and was not missed. */
    static void takenElsewhere() {
        Runnable told = elsewhere;
        elsewhere = null;
        if (told != null) told.run();
    }

    static void closeOnly(Runnable then) { if (only == null) then.run(); else only.close(then); }

    abstract boolean closed();
    abstract boolean taken();
    abstract boolean refuse(Runnable done);

    /** What it draws goes under the screen, which hears from now on how the call is. */
    abstract void show(ViewGroup under, Listener screen);
    /** The screen goes, and this stays for {@link CallRingingService}. */
    abstract void leave();
    /** The call was answered, or is ours: from now on it may hear the microphone. */
    abstract void answer();
    /** Whether it can have pictures. */
    abstract boolean pictures();
    /** Whether the camera may be used from now on. It still has to be turned on. */
    abstract void camera(boolean allowed);
    /** To the camera on the other side of the phone. */
    abstract void flip();
    /** How much at the top and the bottom is drawn over. */
    abstract void edges(int top, int bottom);
    abstract void tap(CallPage.Tap what);
    /** The call is over. The other side may still have to be told, but nothing starts any more. */
    abstract void stop();
    /** Lets go of everything, then runs {@code then}. */
    abstract void close(Runnable then);
}
