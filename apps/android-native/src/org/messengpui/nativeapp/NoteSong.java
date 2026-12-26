package org.messengpui.nativeapp;

import android.content.Context;

/** Plays the part of a song its note picked, over and over until it is stopped. Main thread. */
final class NoteSong {
    /** Implementation choice: as long as the part Messenger lets one pick by itself. The server does not name another. */
    static final int PART_MS = 30_000;

    interface Told { void playing(boolean yes); }

    private final VoiceOutput output;
    private final VoicePlayer.Engine engine;
    private final MediaData file;
    private int from;
    private final Told told;
    private final Runnable around = this::again;
    private boolean ready, playing, closed;

    /** {@code from} is where the part starts, in milliseconds. Starts by itself once it is read. */
    NoteSong(Context context, byte[] song, int from, Told told, Runnable failed) {
        output = new VoiceOutput(context);
        engine = output.engine();
        file = MediaData.of(song);
        this.from = from;
        this.told = told;
        engine.load(file, () -> {
            ready = true;
            engine.seek(start());
            play();
        }, () -> {
            // The song ended before its part did.
            engine.seek(start());
            if (playing && !engine.start(1)) pause();
        }, () -> {
            close();
            failed.run();
        });
    }

    /** Plays the part that starts here instead, from its beginning. */
    void move(int ms) {
        from = ms;
        if (closed || !ready) return;
        engine.seek(start());
        if (playing) {
            output.cancel(around);
            output.later(around, PART_MS);
        } else play();
    }

    private int start() { return from < engine.duration() ? from : 0; }

    void toggle() {
        if (playing) pause();
        else play();
    }

    private void play() {
        if (closed || !ready || playing || !output.takeSound(this::pause)) return;
        if (!engine.start(1)) {
            output.giveSound();
            return;
        }
        playing = true;
        output.later(around, left());
        told.playing(true);
    }

    private long left() { return Math.max(250, PART_MS - Math.max(0, engine.position() - start())); }

    private void again() {
        if (!playing) return;
        engine.seek(start());
        output.later(around, PART_MS);
    }

    void pause() {
        if (!playing) return;
        playing = false;
        output.cancel(around);
        engine.pause();
        output.giveSound();
        told.playing(false);
    }

    void close() {
        if (closed) return;
        pause();
        closed = true;
        engine.release();
        file.release();
    }
}
