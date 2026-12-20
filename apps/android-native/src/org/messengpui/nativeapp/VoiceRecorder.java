package org.messengpui.nativeapp;

import android.content.Context;
import android.media.MediaRecorder;
import android.os.Build;
import java.io.File;

/**
 * Push-to-talk voice-note recording for encrypted chats.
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

    VoiceRecorder(Context context) { this.context = context.getApplicationContext(); }

    Phase phase() { return machine.phase(); }

    /** The cache file being written, or null before the first start. */
    File file() { return file; }

    /**
     * Starts recording into a fresh cache file. False when already recording or the recorder fails;
     * a failed start leaves no file behind.
     */
    boolean start() {
        if (!machine.start(System.currentTimeMillis())) return false;
        boolean opus = opusForSdk(Build.VERSION.SDK_INT);
        file = new File(context.getCacheDir(), recordingName(opus));
        try {
            recorder = new MediaRecorder();
            recorder.setAudioSource(MediaRecorder.AudioSource.MIC);
            recorder.setOutputFormat(opus ? MediaRecorder.OutputFormat.OGG : MediaRecorder.OutputFormat.MPEG_4);
            recorder.setAudioEncoder(opus ? MediaRecorder.AudioEncoder.OPUS : MediaRecorder.AudioEncoder.AAC);
            if (Build.VERSION.SDK_INT >= 29) recorder.setMaxDuration((int) MAX_MILLIS);
            recorder.setOutputFile(file.getAbsolutePath());
            recorder.prepare();
            recorder.start();
            return true;
        } catch (Exception failed) {
            discard();
            return false;
        }
    }

    /** Elapsed so far, capped at five minutes. */
    long elapsed() { return machine.elapsed(System.currentTimeMillis()); }

    /** Stops and keeps the file; the caller reads it and must delete it. False when not recording. */
    boolean stop() {
        if (!machine.stop()) return false;
        releaseRecorder();
        return true;
    }

    /** Stops and deletes the file. Safe to call when idle. */
    void discard() {
        machine.stop();
        releaseRecorder();
        deleteFile();
    }

    private void releaseRecorder() {
        if (recorder != null) {
            try { recorder.stop(); } catch (Exception ignored) { }
            try { recorder.release(); } catch (Exception ignored) { }
            recorder = null;
        }
    }

    private void deleteFile() {
        if (file != null) { file.delete(); file = null; }
    }
}