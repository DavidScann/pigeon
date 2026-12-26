package org.messengpui.nativeapp;

import android.content.Context;
import android.media.AudioFormat;
import android.media.MediaCodec;
import android.media.MediaDataSource;
import android.media.MediaExtractor;
import android.media.MediaFormat;
import android.net.ConnectivityManager;
import android.os.Handler;
import android.os.Looper;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.ShortBuffer;
import java.util.Arrays;

/**
 * How loud a song is all along, read from the song itself on a thread of its own: first the part that is picked,
 * then outwards from it. It takes its pieces after the ones that are played.
 */
final class SongShape {
    static final int STEP_MS = 50;
    /** Implementation choice: how much is read before it is shown. */
    private static final int SLICE_MS = 5_000;
    private static final int STEPS = SLICE_MS / STEP_MS;

    private final MediaPieces pieces;
    private final Runnable changed;
    private final boolean whole;
    private final Handler main = new Handler(Looper.getMainLooper());
    /** Written by the reader, and read once {@link #changed} ran. */
    private volatile float[] levels = {};
    private volatile float quiet, loud = 1;
    /** A row per band of {@link SongBands}, and what is quiet and loud in each. */
    private volatile Tones tones;
    private int near;
    private boolean closed;

    /** {@code changed} runs on the main thread when more is known. */
    SongShape(Context context, MediaPieces pieces, int from, boolean all, Runnable changed) {
        this.pieces = pieces;
        this.changed = changed;
        near = from;
        ConnectivityManager network = context.getSystemService(ConnectivityManager.class);
        // All of a song is about a megabyte. Where that is paid for, only what is listened to is read.
        whole = all && network != null && !network.isActiveNetworkMetered();
        Thread reader = new Thread(this::read, "song-shape");
        reader.setPriority(Thread.MIN_PRIORITY);
        reader.setDaemon(true);
        reader.start();
    }

    /** Reads on from here. */
    synchronized void near(int ms) {
        near = ms;
        notifyAll();
    }

    synchronized void close() {
        closed = true;
        notifyAll();
    }

    /** From 0 to 1 against the rest of the song, or -1 where it is not known. */
    float level(int ms) { return level(ms, STEP_MS); }

    /** The mean of {@code span} milliseconds. */
    float level(int ms, int span) {
        float[] all = levels;
        float sum = 0;
        int count = 0;
        for (int i = Math.max(0, ms / STEP_MS); i < Math.min(all.length, (ms + span + STEP_MS - 1) / STEP_MS); i++) {
            if (all[i] < 0) continue;
            sum += all[i];
            count++;
        }
        return count == 0 ? -1 : against(sum / count, quiet, loud);
    }

    /** How strong each band of {@link SongBands} is, from 0 to 1 against its own usual, or null where it is not known. */
    float[] bands(int ms) {
        Tones now = tones;
        int step = ms / STEP_MS;
        if (now == null || step < 0 || step >= now.all[0].length || now.all[0][step] < 0) return null;
        float[] bands = new float[SongBands.COUNT];
        for (int i = 0; i < bands.length; i++) bands[i] = against(now.all[i][step], now.range[i][0], now.range[i][1]);
        return bands;
    }

    private static final class Tones {
        final float[][] all, range;

        Tones(float[][] all) {
            this.all = all;
            range = new float[all.length][];
            for (int i = 0; i < all.length; i++) range[i] = SongBands.range(all[i]);
        }
    }

    static float against(float level, float quiet, float loud) {
        return loud <= quiet ? 0.5f : Math.max(0, Math.min(1, (level - quiet) / (loud - quiet)));
    }

    /** The slice to read next, or -1: those of the picked part in their order, then the ones nearest to it. */
    static int next(boolean[] done, int near, int part, boolean whole) {
        int first = near / SLICE_MS, last = (near + part - 1) / SLICE_MS;
        for (int i = first; i <= last && i < done.length; i++) if (!done[i]) return i;
        if (whole) for (int away = 1; away < done.length; away++) {
            if (last + away < done.length && !done[last + away]) return last + away;
            if (first - away >= 0 && first - away < done.length && !done[first - away]) return first - away;
        }
        return -1;
    }

    private void read() {
        MediaExtractor file = new MediaExtractor();
        MediaCodec decoder = null;
        try {
            file.setDataSource(new MediaDataSource() {
                @Override public long getSize() { return pieces.length(); }
                @Override public int readAt(long at, byte[] into, int offset, int count) { return pieces.readAt(at, into, offset, count, false); }
                @Override public void close() {}
            });
            MediaFormat format = null;
            for (int i = 0; i < file.getTrackCount() && format == null; i++) {
                MediaFormat track = file.getTrackFormat(i);
                String kind = track.getString(MediaFormat.KEY_MIME);
                if (kind == null || !kind.startsWith("audio/")) continue;
                file.selectTrack(i);
                format = track;
            }
            if (format == null) return;
            int lasts = (int) (format.getLong(MediaFormat.KEY_DURATION) / 1_000);
            float[] all = new float[lasts / STEP_MS + 1];
            Arrays.fill(all, -1);
            float[][] rows = new float[SongBands.COUNT][all.length];
            for (float[] row : rows) Arrays.fill(row, -1);
            boolean[] done = new boolean[lasts / SLICE_MS + 1];
            decoder = MediaCodec.createDecoderByType(format.getString(MediaFormat.KEY_MIME));
            decoder.configure(format, null, null, 0);
            decoder.start();
            while (true) {
                int slice;
                synchronized (this) {
                    while (!closed && (slice = next(done, near, NoteSong.PART_MS, whole)) < 0) wait();
                    if (closed) return;
                    slice = next(done, near, NoteSong.PART_MS, whole);
                }
                float[] now = all.clone();
                SongBands bands = new SongBands(STEPS);
                slice(file, decoder, slice, now, bands);
                float[][] more = new float[rows.length][];
                for (int i = 0; i < rows.length; i++) more[i] = rows[i].clone();
                bands.into(more, slice * STEPS);
                rows = more;
                done[slice] = true;
                all = now;
                float[] known = known(all);
                if (known.length == 0) continue;
                quiet = known[known.length / 20];
                loud = known[known.length - 1 - known.length / 50];
                levels = all;
                tones = new Tones(rows);
                main.post(() -> { if (!closed()) changed.run(); });
            }
        } catch (Exception | OutOfMemoryError unreadable) {
            // It is heard all the same, and its bars stay low.
        } finally {
            if (decoder != null) decoder.release();
            file.release();
        }
    }

    private synchronized boolean closed() { return closed; }

    /** What half seconds of it come to, in order: single beats would make everything else look alike. */
    static float[] known(float[] all) {
        float[] known = new float[all.length / 10 + 1];
        int count = 0;
        for (int i = 0; i + 10 <= all.length; i += 10) {
            float sum = 0;
            for (int j = i; j < i + 10; j++) sum += all[j];
            // A step that is not known is below nothing, and two make the whole of it so.
            if (all[i] >= 0 && all[i + 9] >= 0) known[count++] = Math.max(0, sum / 10);
        }
        known = Arrays.copyOf(known, count);
        Arrays.sort(known);
        return known;
    }

    private void slice(MediaExtractor file, MediaCodec decoder, int slice, float[] all, SongBands bands) {
        long start = slice * SLICE_MS * 1_000L, end = start + SLICE_MS * 1_000L;
        double[] sum = new double[STEPS];
        int[] count = new int[STEPS];
        decoder.flush();
        // A little before, as what follows a jump is not whole yet.
        file.seekTo(Math.max(0, start - 200_000), MediaExtractor.SEEK_TO_PREVIOUS_SYNC);
        MediaCodec.BufferInfo about = new MediaCodec.BufferInfo();
        boolean fed = false;
        for (int idle = 0; idle < 200 && !closed(); idle++) {
            int in = fed ? -1 : decoder.dequeueInputBuffer(0);
            if (in >= 0) {
                int size = file.readSampleData(decoder.getInputBuffer(in), 0);
                fed = size < 0;
                decoder.queueInputBuffer(in, 0, Math.max(0, size), fed ? 0 : file.getSampleTime(), fed ? MediaCodec.BUFFER_FLAG_END_OF_STREAM : 0);
                if (!fed) file.advance();
                idle = 0;
            }
            int out = decoder.dequeueOutputBuffer(about, in >= 0 ? 0 : 5_000);
            if (out < 0) continue;
            idle = 0;
            MediaFormat format = decoder.getOutputFormat(out);
            boolean ended = (about.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0 || about.presentationTimeUs >= end;
            boolean plain = !format.containsKey(MediaFormat.KEY_PCM_ENCODING) || format.getInteger(MediaFormat.KEY_PCM_ENCODING) == AudioFormat.ENCODING_PCM_16BIT;
            ByteBuffer bytes = decoder.getOutputBuffer(out);
            if (bytes != null && plain && about.size > 0) {
                bytes.position(about.offset).limit(about.offset + about.size);
                ShortBuffer sound = bytes.order(ByteOrder.nativeOrder()).asShortBuffer();
                int channels = format.getInteger(MediaFormat.KEY_CHANNEL_COUNT), rate = format.getInteger(MediaFormat.KEY_SAMPLE_RATE);
                add(sound, channels, rate, about.presentationTimeUs - start, sum, count);
                bands.add(sound, channels, rate, about.presentationTimeUs - start);
            }
            decoder.releaseOutputBuffer(out, false);
            if (ended) break;
        }
        for (int i = 0; i < STEPS && slice * STEPS + i < all.length; i++)
            if (count[i] > 0) all[slice * STEPS + i] = (float) Math.sqrt(sum[i] / count[i]) / 32_768;
    }

    /** One channel, and of it every fourth sample, tells enough. {@code at} is where it starts within the slice, in microseconds. */
    static void add(ShortBuffer sound, int channels, int rate, long at, double[] sum, int[] count) {
        int frames = sound.remaining() / channels;
        for (int i = 0; i < frames; i += 4) {
            long time = at + i * 1_000_000L / rate;
            int step = (int) (time / (STEP_MS * 1_000));
            if (time < 0) continue;
            if (step >= sum.length) return;
            int one = sound.get(sound.position() + i * channels);
            sum[step] += (double) one * one;
            count[step]++;
        }
    }
}
