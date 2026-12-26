package org.messengpui.nativeapp;

import java.nio.ShortBuffer;
import java.util.Arrays;

/** How strong the low, middle and high tones of a song are, step by step, for bars that show what is heard. */
final class SongBands {
    /** Bass and drums, the body of voices, their edge, and cymbals and breath. */
    static final int COUNT = 4;
    /** Where one ends and the next begins, in hertz. */
    private static final float[] EDGES = {150, 700, 3_000};

    private final double[][] sum;
    private final int[] heard;
    /** What two passes of each low filter hold. Two make the bands differ enough. */
    private final float[] once = new float[EDGES.length], twice = new float[EDGES.length];

    SongBands(int steps) {
        sum = new double[COUNT][steps];
        heard = new int[steps];
    }

    /** One channel. {@code at} is where it starts, in microseconds; what comes before 0 only settles the filters. */
    void add(ShortBuffer sound, int channels, int rate, long at) {
        int frames = sound.remaining() / channels, first = sound.position();
        float[] keep = new float[EDGES.length];
        for (int i = 0; i < EDGES.length; i++) keep[i] = 1 - (float) Math.exp(-2 * Math.PI * EDGES[i] / rate);
        for (int i = 0; i < frames; i++) {
            float one = sound.get(first + i * channels), below = 0;
            long time = at + i * 1_000_000L / rate;
            int step = time < 0 ? -1 : (int) (time / (SongShape.STEP_MS * 1_000));
            if (step >= heard.length) return;
            for (int band = 0; band < COUNT; band++) {
                float upTo = one;
                if (band < EDGES.length) {
                    once[band] += (one - once[band]) * keep[band];
                    twice[band] += (once[band] - twice[band]) * keep[band];
                    upTo = twice[band];
                }
                float only = upTo - below;
                below = upTo;
                if (step >= 0) sum[band][step] += only * only;
            }
            if (step >= 0) heard[step]++;
        }
    }

    /** Puts what was heard into {@code all}, a row per band, from step {@code from} on. */
    void into(float[][] all, int from) {
        for (int band = 0; band < COUNT; band++)
            for (int i = 0; i < heard.length && from + i < all[band].length; i++)
                if (heard[i] > 0) all[band][from + i] = (float) Math.sqrt(sum[band][i] / heard[i]) / 32_768;
    }

    /** What counts as quiet and as loud in a band: its beats stand out against its own usual strength. */
    static float[] range(float[] all) {
        float[] known = all.clone();
        Arrays.sort(known);
        int none = 0;
        while (none < known.length && known[none] < 0) none++;
        int count = known.length - none;
        return count == 0 ? new float[] {0, 1} : new float[] {known[none + count / 6], known[known.length - 1 - count / 33]};
    }
}
