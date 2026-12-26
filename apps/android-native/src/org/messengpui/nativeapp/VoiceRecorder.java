package org.messengpui.nativeapp;

import android.content.Context;
import android.media.MediaRecorder;
import android.os.Build;
import java.io.File;

/**
 * Push-to-talk voice-note recording for supported chats.
 *
 * <p>The pure rules — mime by API level, file names, elapsed-time formatting, the five-minute cap and
 * the start/stop state machine — are static members so host tests can run them without a device. The
 * MediaRecorder wrapper writes one file in the app's cache directory. The caller deletes that file
 * after the send is queued or the recording is discarded, and recording always stops on pause.
 *
 * <p>Implementation choice: encrypted voice notes are Opus in OGG on Android 10 and later, which is
 * what Messenger's own clients send; earlier phones record AAC in MP4.
 */
final class VoiceRecorder {
    /** The longest recording kept. Also the upload cap the send path enforces. */
    static final long MAX_MILLIS = 5 * 60 * 1000L;

    /** Opus in OGG needs Android 10 (API 29); anything older records AAC in MP4. */
    static boolean opusForSdk(int sdk) { return sdk >= 29; }

    static String mimeForSdk(int sdk) { return opusForSdk(sdk) ? "audio/ogg; codecs=opus" : "audio/mp4"; }

    /** The one cache file name for this device's format. */
    static String recordingName(boolean opus) { return opus ? "voice-note.ogg" : "voice-note.m4a"; }

    /** Elapsed clamped to the cap, so a late tick never reads past 5:00. */
    static long cap(long millis) { return Math.max(0, Math.min(millis, MAX_MILLIS)); }

    /** "0:07", "1:05", "5:00". Negative input reads zero. */
    static String elapsed(long millis) {
        long seconds = cap(millis) / 1000;
        return seconds / 60 + ":" + String.format(java.util.Locale.US, "%02d", seconds % 60);
    }

    /** How often loudness is read, and how many bars a sent voice note states. */
    static final long SAMPLE_MILLIS = 100;
    static final int BARS = 64;
    /** Below this a recording is close to silence, and is not drawn as if it were loud. */
    private static final int QUIET = 1000;

    /**
     * What a voice note states about its sound, laid out as {@link NativeWebSession#voiceNative} gives it:
     * four bytes of seconds, high first, then {@link #BARS} heights from 0 to 100.
     */
    static byte[] shape(long millis, int[] loudness, int count) {
        int seconds = (int) ((cap(millis) + 999) / 1000);
        byte[] out = new byte[4 + (count > 0 ? BARS : 0)];
        for (int i = 0; i < 4; i++) out[i] = (byte) (seconds >>> 24 - 8 * i);
        int loudest = QUIET;
        for (int i = 0; i < count; i++) loudest = Math.max(loudest, loudness[i]);
        for (int bar = 4; bar < out.length; bar++) {
            int from = (int) ((bar - 4L) * count / BARS), to = Math.max(from + 1, (int) ((bar - 3L) * count / BARS));
            int high = 0;
            for (int i = from; i < to; i++) high = Math.max(high, loudness[i]);
            out[bar] = (byte) (high * 100L / loudest);
        }
        return out;
    }

    /**
     * What a voice message that is sent on states: a copy of what it stated itself, else only its length.
     * Empty when neither is known.
     */
    static byte[] shapeOf(byte[] stated, java.util.function.LongSupplier millis) {
        if (stated != null && stated.length >= 4 && (stated[0] | stated[1] | stated[2] | stated[3]) != 0)
            return stated.clone();
        long length = millis.getAsLong();
        if (length <= 0) return new byte[0];
        // Not a recording of ours, so not held to our five minutes.
        int seconds = (int) Math.min((length + 999) / 1000, 24 * 60 * 60);
        return new byte[] {(byte) (seconds >>> 24), (byte) (seconds >>> 16), (byte) (seconds >>> 8), (byte) seconds};
    }

    enum Phase { IDLE, RECORDING }

    /** The recording state machine, without any Android dependency. */
    static final class Machine {
        private Phase phase = Phase.IDLE;
        private long startedAt;

        Phase phase() { return phase; }

        /** True when the recording started now. A second start is refused. */
        boolean start(long now) {
            if (phase != Phase.IDLE) return false;
            phase = Phase.RECORDING;
            startedAt = now;
            return true;
        }

        /** Elapsed since the start, capped; zero when idle. */
        long elapsed(long now) { return phase == Phase.RECORDING ? cap(now - startedAt) : 0; }

        /** True when the recording ended now. Stopping when idle is refused. */
        boolean stop() {
            if (phase != Phase.RECORDING) return false;
            phase = Phase.IDLE;
            return true;
        }
    }

    private final Context context;
    private final Machine machine = new Machine();
    private MediaRecorder recorder;
    private File file;
    private final int[] loudness = new int[(int) (MAX_MILLIS / SAMPLE_MILLIS) + 1];
    private int samples;

    VoiceRecorder(Context context) { this.context = context.getApplicationContext(); }

    Phase phase() { return machine.phase(); }

    /** The cache file being written, or null before the first start. */
    File file() { return file; }

    /**
     * Starts recording into a fresh cache file. False when already recording or the recorder fails;
     * a failed start leaves no file behind.
     */
    boolean start() {
        if (!machine.start(android.os.SystemClock.elapsedRealtime())) return false;
        boolean opus = opusForSdk(Build.VERSION.SDK_INT);
        try {
            File cache = context.getCacheDir();
            if (cache == null) throw new java.io.IOException();
            // Left by a process that was killed; a younger one may still wait to be sent.
            File[] old = cache.listFiles((dir, name) -> name.startsWith("voice-recording-"));
            if (old != null) for (File left : old)
                if (System.currentTimeMillis() - left.lastModified() > 60 * 60_000L) left.delete();
            file = File.createTempFile("voice-recording-", opus ? ".ogg" : ".m4a", cache);
            recorder = new MediaRecorder();
            recorder.setAudioSource(MediaRecorder.AudioSource.MIC);
            recorder.setOutputFormat(opus ? MediaRecorder.OutputFormat.OGG : MediaRecorder.OutputFormat.MPEG_4);
            recorder.setAudioEncoder(opus ? MediaRecorder.AudioEncoder.OPUS : MediaRecorder.AudioEncoder.AAC);
            recorder.setMaxDuration((int) MAX_MILLIS);
            recorder.setMaxFileSize(AttachmentInput.LIMIT);
            recorder.setOutputFile(file.getAbsolutePath());
            recorder.prepare();
            recorder.start();
            samples = 0;
            recorder.getMaxAmplitude(); // The first call only starts the measuring.
            return true;
        } catch (Exception failed) {
            discard();
            return false;
        }
    }

    /** Elapsed so far, capped at five minutes. */
    long elapsed() { return machine.elapsed(android.os.SystemClock.elapsedRealtime()); }

    /** Notes the loudest sound since the last call. */
    void sample() {
        if (recorder == null || samples == loudness.length) return;
        try { loudness[samples] = Math.max(0, recorder.getMaxAmplitude()); samples++; }
        catch (RuntimeException failed) { /* The bars are only a picture. */ }
    }

    /** The last loudness noted, as {@link #level} draws it. */
    float level() { return samples == 0 ? 0 : level(loudness[samples - 1]); }

    /** How tall a sound is drawn as it comes, 0 to 1. The ear hears loudness in steps, not in sums: quiet speech shows. */
    static float level(int amplitude) {
        if (amplitude <= 0) return 0;
        double decibels = 20 * Math.log10(amplitude / 32767d);
        return (float)Math.max(0, Math.min(1, (decibels + 48) / 42));
    }

    /** {@link #shape} of what was recorded. */
    byte[] shape(long millis) { return shape(millis, loudness, samples); }

    /** Stops and keeps the file; the caller reads it and must delete it. False when not recording. */
    boolean stop() {
        if (!machine.stop()) return false;
        if (releaseRecorder()) return true;
        deleteFile();
        return false;
    }

    /** Stops and deletes the file. Safe to call when idle. */
    void discard() {
        machine.stop();
        releaseRecorder();
        deleteFile();
    }

    private boolean releaseRecorder() {
        if (recorder == null) return false;
        try {
            recorder.stop();
            return true;
        } catch (RuntimeException failed) {
            return false;
        } finally {
            try { recorder.release(); } catch (RuntimeException ignored) { }
            recorder = null;
        }
    }

    private void deleteFile() {
        if (file != null) { file.delete(); file = null; }
    }
}