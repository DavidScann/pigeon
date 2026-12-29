package org.messengpui.nativeapp;

import java.util.Arrays;

/** How loud a sound is all along, read as it is converted, and what a voice message states of it. No Android classes, host-tested. */
final class SoundShape {
    /** One level is kept for each tenth of a second. */
    private static final int LEVELS = 10;
    /** As many as a recording of ours states. */
    static final int BARS = 64;

    private final int step;
    private float[] levels = new float[256];
    private int count, within;
    private long frames;
    private double sum;

    SoundShape(int rate) { step = Math.max(1, rate / LEVELS); }

    /** One frame's loudness, from -32768 to 32767. */
    void add(int sample) {
        sum += (double) sample * sample;
        frames++;
        if (++within == step) close();
    }

    private void close() {
        if (count == levels.length) levels = Arrays.copyOf(levels, count * 2);
        levels[count++] = (float) Math.sqrt(sum / within);
        sum = 0;
        within = 0;
    }

    /**
     * Four bytes of seconds, high first, then up to {@link #BARS} heights from 0 to 100 against the
     * loudest, as a recording of ours has them. Empty for no sound. Nothing is added afterwards.
     */
    byte[] stated(int rate) {
        if (frames == 0) return new byte[0];
        if (within > 0) close();
        int bars = Math.min(BARS, count);
        float[] means = new float[bars];
        // Below this it is close to silence, and is not drawn as if it were loud.
        float most = 330;
        for (int bar = 0; bar < bars; bar++) {
            int from = (int) ((long) bar * count / bars), to = (int) ((bar + 1L) * count / bars);
            for (int i = from; i < to; i++) means[bar] += levels[i] / (to - from);
            most = Math.max(most, means[bar]);
        }
        int seconds = (int) Math.min((frames + rate - 1) / rate, 24 * 60 * 60);
        byte[] out = new byte[4 + bars];
        for (int i = 0; i < 4; i++) out[i] = (byte) (seconds >>> 24 - 8 * i);
        for (int bar = 0; bar < bars; bar++) out[4 + bar] = (byte) Math.round(means[bar] * 100 / most);
        return out;
    }
}
