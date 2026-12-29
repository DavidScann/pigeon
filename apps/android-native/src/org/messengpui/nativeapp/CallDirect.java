package org.messengpui.nativeapp;

import android.content.Context;
import android.media.AudioManager;
import android.media.ToneGenerator;
import android.net.ConnectivityManager;
import android.net.Network;
import android.os.Handler;
import android.os.Looper;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import org.json.JSONObject;

/**
 * A call that this app carries itself, without a page of Meta's: see the {@code messenger-call} crate. A call that can't go this way goes on in a {@link CallBrowser}, as if it had begun there. The call of a group has no page to go on in.
 */
final class CallDirect extends CallCarrier {
    private static final int LOOK_MS = 1_000, SAYING_MS = 700, TELL_MS = 500;
    /** The server says which call it is only after a while, and until then it can't be taken back. */
    private static final int TAKING_BACK_MS = 1_500, TONE_VOLUME = 60;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final Context context;
    private final String account;
    private final CallSound sound = new CallSound();
    private final boolean group, video;
    /** Who else is in the call of a group. */
    private String[] people = {};
    /** Heard while the other person's phone rings. */
    private ToneGenerator tone;
    private CallBrowser instead;
    /** This side's camera while it is on. */
    private CallCamera camera;
    private CallPictures pictures;
    private Network network;
    private ViewGroup place;
    private Listener listener;
    private Runnable declined;
    private String failed;
    /** Its line is open, or could not be opened. Before that it could still end the line of a call after it. */
    private boolean begun;
    private boolean rang, opened, answered, sounds, muted, over, cut;
    /** The screen shows how long the call has lasted, and hears it from here. */
    private final Runnable again = this::tell;
    private volatile boolean closed;
    private CallPage.Phase phase = CallPage.Phase.OPENING;

    CallDirect(Context app, String account, String peer, boolean group, boolean incoming, boolean video) {
        super(peer, incoming);
        context = app;
        this.account = account;
        this.group = group;
        this.video = video;
        new Thread(this::listen, "call-news").start();
    }

    private void listen() {
        boolean open = begin();
        main.post(() -> { begun = true; if (open) opened(); else other(); });
        while (open && !closed) {
            int news = NativeCallLine.newsNative(LOOK_MS);
            if (news != NativeCallLine.NOTHING) main.post(() -> heard(news));
            if (news >= NativeCallLine.ENDED) return;
        }
    }

    /** The device's key and the session stay in memory no longer than this. */
    private boolean begin() {
        try (NativeSessionStore.Candidate session = NativeSessionStore.forWebSession(context, account).readCandidate(account);
             NativeSessionStore.Candidate device = NativeSessionStore.forE2eeDeviceKey(context, account).readCandidate(account)) {
            // Only a call between two is proven with the key of encrypted chats.
            if (session == null || device == null && !group) return false;
            byte[] signedIn = session.takeBytes(), key = device == null ? new byte[0] : device.takeBytes();
            try {
                String cookies = new JSONObject(new String(signedIn, StandardCharsets.UTF_8)).getString("cookie");
                String files = context.getNoBackupFilesDir().getPath();
                return group ? NativeCallLine.enterNative(account, cookies, peer, video)
                        : NativeCallLine.openNative(files, account, key, cookies, peer, !incoming, video);
            } finally {
                Arrays.fill(signedIn, (byte) 0);
                Arrays.fill(key, (byte) 0);
            }
        } catch (Exception | LinkageError unreadable) { return false; }
    }

    private void opened() {
        opened = true;
        if (closed || over) { NativeCallLine.leaveNative(); return; }
        if (declined != null) { NativeCallLine.leaveNative(); return; }
        if (pictures != null) pictures.begin();
        try { context.getSystemService(ConnectivityManager.class).registerDefaultNetworkCallback(networks, main); } catch (RuntimeException unknown) { /* It stays where it is. */ }
        if (answered) take();
    }

    /** From Wi-Fi to mobile data, or back. The first one named is where it began. */
    private final ConnectivityManager.NetworkCallback networks = new ConnectivityManager.NetworkCallback() {
        @Override public void onAvailable(Network now) {
            if (network != null && !network.equals(now) && !closed && !over) NativeCallLine.movedNative();
            network = now;
        }
    };

    private void take() {
        NativeCallLine.muteNative(muted);
        NativeCallLine.cameraNative(camera != null);
        if (incoming && !group) NativeCallLine.answerNative();
    }

    private void heard(int news) {
        if (closed || over || instead != null) return;
        switch (news) {
            case NativeCallLine.RINGS: case NativeCallLine.RINGS_WITH_VIDEO:
                rang = true;
                if (incoming) return;
                phase = CallPage.Phase.CALLING;
                ringback(true);
                tell();
                return;
            case NativeCallLine.NOT_FOR_US:
                other();
                return;
            case NativeCallLine.TALKING:
                ringback(false);
                if (!sounds) { sounds = true; sound.begin(); }
                phase = CallPage.Phase.TALKING;
                cut = false;
                if (camera != null) camera.send();
                tell();
                return;
            case NativeCallLine.SHOWS: case NativeCallLine.SHOWS_NOT:
                if (pictures != null) pictures.shows(news == NativeCallLine.SHOWS);
                tell();
                return;
            case NativeCallLine.PEOPLE:
                String[] now = NativeCallLine.peopleNative();
                if (now != null) people = now;
                tell();
                return;
            case NativeCallLine.CUT:
                cut = true;
                tell();
                return;
            case NativeCallLine.CONNECTING:
                ringback(false);
                phase = incoming ? CallPage.Phase.CALLING : CallPage.Phase.OPENING;
                tell();
                return;
            default:
                if (news == NativeCallLine.ELSEWHERE) takenElsewhere();
                // The page can still try where this could not even hear the ring.
                if (news == NativeCallLine.FAILED && !rang && !group) { other(); return; }
                // Nobody is rung for a group, so what did not come about there is the connection.
                fail(news == NativeCallLine.UNANSWERED && !group ? "No answer" : news == NativeCallLine.LOST ? "Call lost" : news == NativeCallLine.ELSEWHERE ? "Answered on another device"
                        : news == NativeCallLine.UNPROVEN || news == NativeCallLine.FAILED || news == NativeCallLine.UNANSWERED ? "Couldn’t connect" : "Call ended");
        }
    }

    private void ringback(boolean on) {
        if (on == (tone != null)) return;
        // Stopping waits for the speaker, for seconds where that just goes elsewhere.
        if (!on) { new Thread(tone::release, "call-tone").start(); tone = null; return; }
        try {
            tone = new ToneGenerator(AudioManager.STREAM_VOICE_CALL, TONE_VOLUME);
            tone.startTone(ToneGenerator.TONE_SUP_RINGTONE);
        } catch (RuntimeException silent) { /* The screen says that it rings. */ }
    }

    private void tell() {
        main.removeCallbacks(again);
        if (listener == null || over || closed) return;
        if (phase == CallPage.Phase.TALKING) main.postDelayed(again, TELL_MS);
        CallPage.Reading now = new CallPage.Reading(phase, false, muted, null);
        now.cut = cut;
        now.people = people;
        now.cameraReady = true;
        now.camera = camera != null;
        now.mine = pictures != null && pictures.mine();
        now.theirs = pictures != null && pictures.theirs();
        listener.read(now);
    }

    private void fail(String why) {
        over = true;
        ringback(false);
        dark();
        failed = why;
        if (listener != null) listener.over(why);
    }

    /** Goes on with Meta's page, which is told all that this was told. */
    private void other() {
        if (closed || over || instead != null) return;
        if (opened) NativeCallLine.leaveNative();
        // Meta's page has no call of a group to go on with.
        if (group) { fail("Couldn’t start the call"); return; }
        boolean on = camera != null;
        dark();
        letGo();
        instead = CallBrowser.open(context, account, peer, incoming, video);
        if (instead == null) { fail("Couldn’t start the call"); return; }
        if (declined != null) { instead.refuse(declined); return; }
        if (place != null) instead.show(place, listener);
        instead.camera(on);
        if (answered) instead.answer();
    }

    @Override boolean closed() { return closed; }
    @Override boolean alone() { return begun && instead == null; }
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
        if (instead != null) { instead.show(under, screen); return; }
        if (failed != null) { screen.over(failed); return; }
        if (group) return; // Pictures of a group are not taken yet.
        pictures = new CallPictures(under.getContext(), this::tell);
        // Under the screen's own.
        under.addView(pictures, under.getChildCount() - 1, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        if (opened) pictures.begin();
    }

    @Override void leave() {
        letGo();
        place = null;
        listener = null;
        if (instead != null) instead.leave();
    }

    @Override void answer() {
        answered = true;
        if (instead != null) instead.answer(); else if (opened) take();
    }

    /** Goes on at once: one sees oneself before the other person does. */
    @Override void camera(boolean allowed) {
        if (instead != null) { instead.camera(allowed); return; }
        if (over || closed || allowed == (camera != null)) return;
        if (allowed) {
            CallCamera[] made = new CallCamera[1];
            made[0] = camera = new CallCamera(context, () -> main.post(() -> { if (camera == made[0]) camera(false); }));
            if (phase == CallPage.Phase.TALKING) camera.send();
            if (pictures != null) pictures.camera(camera);
        } else dark();
        if (opened) NativeCallLine.cameraNative(allowed);
        tell();
    }

    /** This side's camera goes off. */
    private void dark() {
        if (camera == null) return;
        camera.end();
        camera = null;
        if (pictures != null) pictures.camera(null);
    }

    private void letGo() {
        if (pictures == null) return;
        pictures.end();
        if (pictures.getParent() != null) ((ViewGroup) pictures.getParent()).removeView(pictures);
        pictures = null;
    }

    @Override void flip() { if (instead != null) instead.flip(); else if (camera != null) camera.flip(); }
    @Override void edges(int top, int bottom) { if (instead != null) instead.edges(top, bottom); else if (pictures != null) pictures.edges(top, bottom); }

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
        ringback(false);
        dark();
        if (sounds) new Thread(sound::end, "call-ends").start();
        sounds = false;
    }

    @Override void close(Runnable then) {
        if (closed) return;
        stop();
        closed = true;
        listener = null;
        letGo();
        try { context.getSystemService(ConnectivityManager.class).unregisterNetworkCallback(networks); } catch (RuntimeException never) { /* It did not come so far. */ }
        main.removeCallbacksAndMessages(null);
        if (instead != null) instead.close(then); else main.postDelayed(then, incoming || rang ? SAYING_MS : TAKING_BACK_MS);
    }
}
