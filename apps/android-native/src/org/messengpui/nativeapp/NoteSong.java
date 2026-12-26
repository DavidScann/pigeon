package org.messengpui.nativeapp;

import android.content.Context;
import android.media.AudioManager;

/** Plays the part of a song its note picked, over and over until it is stopped. Main thread. */
final class NoteSong {
    /** Implementation choice: as long as the part Messenger lets one pick by itself. The server does not name another. */
    static final int PART_MS = 30_000;
    static final int LOADING = 0, PLAYING = 1, PAUSED = 2;
    /** Implementation choices: how often the place is told, and how long it stands still before that is called loading. */
    private static final long TICK_MS = 50, STILL_MS = 400;

    interface Told {
        void state(int state);
        /** Where in the song it is, while it plays. */
        default void at(int ms) {}
        /** It cannot be played. Nothing follows. */
        void failed();
    }

    private final VoiceOutput output;
    private final VoiceOutput.Sound engine;
    private final MediaPieces pieces;
    private final Told told;
    private final Runnable tick = this::tick;
    private int from, state = LOADING, last = -1, moving;
    private long still;
    private boolean ready, playing, closed;

    /** {@code from} is where the part starts, in milliseconds. Starts by itself as soon as enough of it has come. */
    NoteSong(Context context, MediaPieces.Source source, int from, Told told) {
        output = VoiceOutput.music(context);
        engine = output.sound();
        pieces = new MediaPieces(source);
        this.from = from;
        this.told = told;
        told.state(LOADING);
        pieces.open(good -> output.later(() -> {
            if (closed) return;
            if (good) load();
            else fail();
        }, 0));
    }

    /** Reads how loud it is, all along or only the part. Close it before this. */
    SongShape shape(Context context, Runnable changed, boolean whole) { return new SongShape(context, pieces, from, whole, changed); }

    /** Whether nothing would be heard, as media is turned all the way down. */
    static boolean muted(Context context) {
        AudioManager audio = (AudioManager) context.getSystemService(Context.AUDIO_SERVICE);
        return audio != null && audio.getStreamVolume(AudioManager.STREAM_MUSIC) == 0;
    }

    private void load() {
        engine.load(pieces, () -> {
            ready = true;
            engine.seek(start());
            play();
        }, () -> {
            // The song ended before its part did, or no more of it could be had.
            if (pieces.broken()) {
                fail();
                return;
            }
            engine.seek(start());
            if (playing && !engine.start(1)) pause();
        }, this::fail);
    }

    private void fail() {
        if (closed) return;
        close();
        told.failed();
    }

    /** Fetches what starts here before it is played. {@code lasts} is the length of the song in milliseconds. */
    void ahead(int ms, int lasts) { if (lasts > 0) pieces.ahead((float) ms / lasts); }

    /** Plays the part that starts here instead, from its beginning. */
    void move(int ms) {
        from = ms;
        if (closed || !ready) return;
        engine.seek(start());
        still = moving = 0;
        if (!playing) play();
    }

    private int start() { return from < engine.duration() ? from : 0; }

    void toggle() {
        if (!ready) return;
        if (playing) pause();
        else play();
    }

    private void play() {
        if (closed || !ready || playing) return;
        if (!output.takeSound(this::pause)) {
            say(PAUSED);
            return;
        }
        if (!engine.start(1)) {
            output.giveSound();
            say(PAUSED);
            return;
        }
        playing = true;
        last = -1;
        still = moving = 0;
        say(LOADING);
        tick();
    }

    private void tick() {
        if (!playing) return;
        if (pieces.broken()) {
            fail();
            return;
        }
        int at = engine.position();
        if (at - start() >= PART_MS) {
            engine.seek(start());
            at = start();
        }
        // A seek settles a little beside where it was asked to, which is not playing yet.
        if (at != last && last >= 0 && ++moving > 1) {
            still = 0;
            say(PLAYING);
            told.at(at);
        } else if (at == last && (still += TICK_MS) >= STILL_MS) {
            moving = 0;
            say(LOADING);
        }
        last = at;
        output.later(tick, TICK_MS);
    }

    private void say(int now) {
        if (state == now) return;
        state = now;
        told.state(now);
    }

    void pause() {
        if (!playing) return;
        playing = false;
        output.cancel(tick);
        engine.pause();
        output.giveSound();
        say(PAUSED);
    }

    void close() {
        if (closed) return;
        // First, as the player would otherwise be waited for while it waits for a piece.
        pieces.close();
        if (playing) {
            playing = false;
            output.cancel(tick);
            output.giveSound();
        }
        closed = true;
        engine.release();
    }
}
