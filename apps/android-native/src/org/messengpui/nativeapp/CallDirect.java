package org.messengpui.nativeapp;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import android.view.ViewGroup;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import org.json.JSONObject;

/**
 * A voice call from someone that this app carries itself, without a page of Meta's: see the {@code messenger-call}
 * crate. A call that can't go this way goes on in a {@link CallBrowser}, as if it had begun there.
 */
final class CallDirect extends CallCarrier {
    private static final int LOOK_MS = 1_000, SAYING_MS = 700, TELL_MS = 500;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final Context context;
    private final String account;
    private final CallSound sound = new CallSound();
    private CallBrowser instead;
    private ViewGroup place;
    private Listener listener;
    private Runnable declined;
    private String failed;
    private boolean rang, opened, answered, sounds, muted, over, cut;
    /** The screen shows how long the call has lasted, and hears it from here. */
    private final Runnable again = this::tell;
    private volatile boolean closed;
    private CallPage.Phase phase = CallPage.Phase.OPENING;

    CallDirect(Context app, String account, String peer) {
        super(peer, true);
        context = app;
        this.account = account;
        new Thread(this::listen, "call-news").start();
    }

    private void listen() {
        boolean open = begin();
        main.post(() -> { if (open) opened(); else other(); });
        while (open && !closed) {
            int news = NativeCallLine.newsNative(LOOK_MS);
            if (news != NativeCallLine.NOTHING) main.post(() -> heard(news));
            if (news >= NativeCallLine.ENDED) return;
        }
    }

    /** The device's key and the session stay in memory no longer than this. */
    private boolean begin() {
        try (NativeSessionStore.Candidate session = NativeSessionStore.forWebSession(context).readCandidate(account);
             NativeSessionStore.Candidate device = NativeSessionStore.forE2eeDeviceKey(context).readCandidate(account)) {
            if (session == null || device == null) return false;
            byte[] signedIn = session.takeBytes(), key = device.takeBytes();
            try {
                String cookies = new JSONObject(new String(signedIn, StandardCharsets.UTF_8)).getString("cookie");
                return NativeCallLine.openNative(context.getNoBackupFilesDir().getPath(), account, key, cookies, peer);
            } finally {
                Arrays.fill(signedIn, (byte) 0);
                Arrays.fill(key, (byte) 0);
            }
        } catch (Exception | LinkageError unreadable) { return false; }
    }

    private void opened() {
        opened = true;
        if (closed) { NativeCallLine.leaveNative(); return; }
        if (declined != null) NativeCallLine.leaveNative(); else if (answered) take();
    }

    private void take() {
        NativeCallLine.muteNative(muted);
        NativeCallLine.answerNative();
    }

    private void heard(int news) {
        if (closed || over || instead != null) return;
        switch (news) {
            case NativeCallLine.RINGS: case NativeCallLine.RINGS_WITH_VIDEO:
                rang = true;
                return;
            case NativeCallLine.NOT_FOR_US:
                other();
                return;
            case NativeCallLine.TALKING:
                if (!sounds) { sounds = true; sound.begin(); }
                phase = CallPage.Phase.TALKING;
                cut = false;
                tell();
                return;
            case NativeCallLine.CUT:
                cut = true;
                tell();
                return;
            case NativeCallLine.CONNECTING:
                phase = CallPage.Phase.CALLING;
                tell();
                return;
            default:
                if (news == NativeCallLine.ELSEWHERE) takenElsewhere();
                // The page can still try where this could not even hear the ring.
                if (news == NativeCallLine.FAILED && !rang) { other(); return; }
                fail(news == NativeCallLine.LOST ? "Call lost" : news == NativeCallLine.ELSEWHERE ? "Answered on another device"
                        : news == NativeCallLine.UNPROVEN || news == NativeCallLine.FAILED ? "Couldn’t connect" : "Call ended");
        }
    }

    private void tell() {
        main.removeCallbacks(again);
        if (listener == null || over || closed) return;
        if (phase == CallPage.Phase.TALKING) main.postDelayed(again, TELL_MS);
        CallPage.Reading now = new CallPage.Reading(phase, false, muted, null);
        now.cut = cut;
        listener.read(now);
    }

    private void fail(String why) {
        over = true;
        failed = why;
        if (listener != null) listener.over(why);
    }

    /** Goes on with Meta's page, which is told all that this was told. */
    private void other() {
        if (closed || over || instead != null) return;
        if (opened) NativeCallLine.leaveNative();
        instead = CallBrowser.open(context, account, peer, true, false);
        if (instead == null) { fail("Couldn’t start the call"); return; }
        if (declined != null) { instead.refuse(declined); return; }
        if (place != null) instead.show(place, listener);
        if (answered) instead.answer();
    }

    @Override boolean closed() { return closed; }
    @Override boolean taken() { return listener != null; }

    @Override boolean refuse(Runnable done) {
        if (instead != null) return instead.refuse(done);
        if (answered || declined != null) return false;
        declined = done;
        if (opened) NativeCallLine.leaveNative();
        main.postDelayed(done, SAYING_MS);
        return true;
    }

    @Override void show(ViewGroup under, Listener screen) {
        place = under;
        listener = screen;
        if (instead != null) instead.show(under, screen); else if (failed != null) screen.over(failed);
    }

    @Override void leave() {
        place = null;
        listener = null;
        if (instead != null) instead.leave();
    }

    @Override void answer() {
        answered = true;
        if (instead != null) instead.answer(); else if (opened) take();
    }

    @Override boolean pictures() { return false; }
    @Override void camera(boolean allowed) { if (instead != null) instead.camera(allowed); }
    @Override void flip() { if (instead != null) instead.flip(); }
    @Override void edges(int top, int bottom) { if (instead != null) instead.edges(top, bottom); }

    @Override void tap(CallPage.Tap what) {
        if (instead != null) { instead.tap(what); return; }
        if (what != CallPage.Tap.MUTE && what != CallPage.Tap.UNMUTE) return;
        muted = what == CallPage.Tap.MUTE;
        if (opened) NativeCallLine.muteNative(muted);
        if (phase != CallPage.Phase.OPENING) tell();
    }

    @Override void stop() {
        if (instead != null) { instead.stop(); return; }
        if (opened && !over) NativeCallLine.leaveNative();
        over = true;
        if (sounds) new Thread(sound::end, "call-ends").start();
        sounds = false;
    }

    @Override void close(Runnable then) {
        if (closed) return;
        stop();
        closed = true;
        listener = null;
        main.removeCallbacksAndMessages(null);
        if (instead != null) instead.close(then); else main.postDelayed(then, SAYING_MS);
    }
}
