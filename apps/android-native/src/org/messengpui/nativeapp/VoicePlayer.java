package org.messengpui.nativeapp;

import java.util.Locale;
import java.util.function.Consumer;

/**
 * The one owner of voice message playback. It holds at most one prepared sound and that file, in memory or, for
 * a large one, on disk, which it lets go of when it is done with it. A row only shows it: rows come and go while it plays. The player, the sound focus and
 * the clock are handed in. Main thread only.
 */
final class VoicePlayer {
    static final int IDLE = 0, LOADING = 1, PLAYING = 2, PAUSED = 3, FAILED = 4;
    /** How often the bar moves while something plays. Nothing is scheduled otherwise. */
    static final int TICK_MS = 100;
    static final float[] SPEEDS = {1f, 1.5f, 2f};
    /** The last speed chosen, for the next message too. Kept while the process lives, never written. */
    private static float chosen = SPEEDS[0];

    /** A row that shows one message. */
    interface Bubble {
        /** {@code duration} is 0 while the length is not known. */
        void show(int phase, int position, int duration, float speed);
    }

    /** One prepared sound. */
    interface Engine {
        /** Exactly one of {@code ready} and {@code failed} follows; {@code ended} and {@code failed} may later. */
        void load(MediaData file, Runnable ready, Runnable ended, Runnable failed);
        int duration();
        int position();
        boolean start(float speed);
        void pause();
        void seek(int millis);
        void speed(float speed);
        void release();
    }

    interface Host {
        Engine engine();
        /** False when the sound cannot be had, such as during a call. {@code lost} runs when it is taken. */
        boolean takeSound(Runnable lost);
        void giveSound();
        void later(Runnable task, long delay);
        void cancel(Runnable task);
        /** The length of a message once its sound is read. */
        default void learned(String key, int millis) {}
    }

    /**
     * Reads one message's file away from the main thread; {@code done} gets null when it cannot be had, else a
     * file that is the player's to release.
     */
    interface Fetch {
        void fetch(Consumer<MediaData> done);
        /** Nothing will be done with what is being read. */
        default void cancel() {}
    }

    private final Host host;
    private String key;
    private Bubble bubble;
    private Engine engine;
    private MediaData file;
    /** What is reading a file that has not come yet. */
    private Fetch reading;
    private int phase = IDLE, position, duration, known, generation;
    private boolean autoplay, finished;
    /** A place chosen while loading, as a part of the length, or -1. */
    private float wanted = -1;
    private final Runnable tick = () -> {
        if (phase != PLAYING) return;
        position = clamp(engine.position());
        tell();
        schedule();
    };

    VoicePlayer(Host host) { this.host = host; }

    /** The message that is loading, playing, paused or failed, or null. */
    String key() { return key; }

    int phase() { return phase; }

    static float speed() { return chosen; }

    /** Minutes and seconds, as playback times are written. */
    static String clock(int millis) {
        int seconds = Math.max(0, millis) / 1000;
        return String.format(Locale.ROOT, "%d:%02d", seconds / 60, seconds % 60);
    }

    /**
     * {@code row} shows the message {@code of} now, whose stated length is {@code millis} or 0. A row that
     * showed the one being played and shows another lets go of it.
     */
    void show(Bubble row, String of, int millis) {
        if (of.equals(key)) {
            bubble = row;
            known = millis;
            tell();
            schedule();
            return;
        }
        forget(row);
        row.show(IDLE, 0, millis, chosen);
    }

    /** The row shows no voice message any more. */
    void forget(Bubble row) {
        if (bubble != row) return;
        bubble = null;
        host.cancel(tick);
    }

    /** The play button: starts this message, or pauses it, or starts again what failed or was still loading. */
    void press(Bubble row, String of, int millis, Fetch fetch) {
        if (of.equals(key)) {
            bubble = row;
            known = millis;
            if (phase == PLAYING) pause();
            else if (phase == PAUSED) play();
            else if (phase == LOADING && !autoplay) autoplay = true;
            else if (phase == LOADING) stop();
            else {
                stop();
                press(row, of, millis, fetch);
            }
            return;
        }
        stop();
        key = of;
        bubble = row;
        known = millis;
        phase = LOADING;
        autoplay = true;
        int ticket = ++generation;
        tell();
        reading = fetch;
        fetch.fetch(read -> loaded(ticket, read));
    }

    private void loaded(int ticket, MediaData read) {
        if (ticket != generation) {
            if (read != null) read.release();
            return;
        }
        reading = null;
        if (read == null) {
            fail();
            return;
        }
        file = read;
        engine = host.engine();
        engine.load(read, () -> {
            if (ticket != generation) return;
            duration = Math.max(0, engine.duration());
            if (duration > 0) host.learned(key, duration);
            position = 0;
            if (wanted >= 0) {
                position = Math.round(wanted * duration);
                engine.seek(position);
                wanted = -1;
            }
            phase = PAUSED;
            if (autoplay) play();
            else tell();
        }, () -> {
            if (ticket != generation) return;
            host.cancel(tick);
            finished = true;
            position = duration;
            phase = PAUSED;
            host.giveSound();
            tell();
        }, () -> { if (ticket == generation) fail(); });
    }

    private void play() {
        if (finished) {
            finished = false;
            position = 0;
            engine.seek(0);
        }
        int ticket = generation;
        if (!host.takeSound(() -> { if (ticket == generation) pause(); })) {
            phase = PAUSED;
            tell();
            return;
        }
        if (!engine.start(chosen)) {
            fail();
            return;
        }
        phase = PLAYING;
        tell();
        schedule();
    }

    /** Stops the sound and keeps the place. One still loading will not start by itself. */
    void pause() {
        autoplay = false;
        if (phase != PLAYING) return;
        host.cancel(tick);
        engine.pause();
        position = clamp(engine.position());
        phase = PAUSED;
        host.giveSound();
        tell();
    }

    /** The bar was moved to this part of the message. */
    void seek(String of, float part) {
        if (!of.equals(key)) return;
        part = Math.max(0, Math.min(1, part));
        if (phase == LOADING) {
            wanted = part;
        } else if (phase == PLAYING || phase == PAUSED) {
            position = Math.round(part * duration);
            finished = false;
            engine.seek(position);
        } else return;
        tell();
    }

    /** The next speed, which later messages keep. */
    void faster() {
        int next = 0;
        for (int i = 0; i < SPEEDS.length; i++) if (SPEEDS[i] == chosen) next = (i + 1) % SPEEDS.length;
        chosen = SPEEDS[next];
        if (phase == PLAYING) engine.speed(chosen);
        tell();
    }

    /** Ends it: the player is released, the file is let go and a load on its way is dropped. */
    void stop() {
        if (key == null) return;
        ++generation;
        letGo();
        Bubble was = bubble;
        int length = duration > 0 ? duration : known;
        key = null;
        bubble = null;
        phase = IDLE;
        position = duration = known = 0;
        wanted = -1;
        finished = autoplay = false;
        if (was != null) was.show(IDLE, 0, length, chosen);
    }

    /**
     * Ends the current message if it is no longer there, such as one unsent or expired. {@code gone} looks,
     * on another thread if it needs to; an answer about an earlier message changes nothing.
     */
    void check(Consumer<Consumer<Boolean>> gone) {
        if (key == null) return;
        int ticket = generation;
        gone.accept(answer -> { if (answer && ticket == generation) stop(); });
    }

    private void fail() {
        ++generation;
        letGo();
        phase = FAILED;
        position = 0;
        wanted = -1;
        finished = false;
        tell();
    }

    private void letGo() {
        host.cancel(tick);
        if (reading != null) reading.cancel();
        reading = null;
        if (engine != null) engine.release();
        engine = null;
        if (file != null) file.release();
        file = null;
        host.giveSound();
    }

    private void schedule() {
        host.cancel(tick);
        if (phase == PLAYING && bubble != null) host.later(tick, TICK_MS);
    }

    private int clamp(int millis) { return Math.max(0, duration > 0 ? Math.min(millis, duration) : millis); }

    private void tell() {
        if (bubble == null) return;
        int length = duration > 0 ? duration : known;
        int at = phase == LOADING ? wanted < 0 ? 0 : Math.round(wanted * length) : position;
        bubble.show(phase, at, length, chosen);
    }

    // ---- what a received message states about its sound ---------------------------------------

    /** Bars drawn for one message. */
    static final int BARS = 32;

    /** A voice note's length, and its loudness as {@link #BARS} heights from 0 to 100, or null for none. */
    static final class Shape {
        static final Shape NONE = new Shape(0, null);
        final int millis;
        final byte[] bars;

        Shape(int millis, byte[] bars) {
            this.millis = millis;
            this.bars = bars;
        }

        /** From {@link NativeWebSession#voiceNative}: four bytes of seconds, then a byte for each stated bar. */
        static Shape of(byte[] stated) {
            if (stated == null || stated.length < 4) return NONE;
            long seconds = 0;
            for (int i = 0; i < 4; i++) seconds = seconds << 8 | stated[i] & 255;
            int count = stated.length - 4;
            int loudest = 0;
            for (int i = 4; i < stated.length; i++) loudest = Math.max(loudest, stated[i] & 255);
            byte[] bars = null;
            if (loudest > 0) {
                bars = new byte[BARS];
                for (int bar = 0; bar < BARS; bar++) {
                    int from = bar * count / BARS, to = Math.max(from + 1, (bar + 1) * count / BARS);
                    int high = 0;
                    for (int i = from; i < to; i++) high = Math.max(high, stated[4 + i] & 255);
                    bars[bar] = (byte)(high * 100 / loudest);
                }
            }
            return new Shape((int)Math.min(seconds, 24 * 60 * 60) * 1000, bars);
        }
    }
}
