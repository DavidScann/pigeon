package org.messengpui.nativeapp;

import android.annotation.SuppressLint;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.AudioTrack;
import android.media.MediaRecorder;
import android.media.audiofx.AcousticEchoCanceler;
import android.media.audiofx.NoiseSuppressor;
import android.os.Process;

/** The microphone and the speaker of a call that this app carries itself. Where they are is up to {@link CallAudio}. */
final class CallSound {
    private static final int RATE = 48_000, TURN = RATE / 100;

    private volatile boolean on = true;
    private final Thread hears = new Thread(this::hear, "call-hears"), speaks = new Thread(this::speak, "call-speaks");

    void begin() {
        speaks.start();
        hears.start();
    }

    /** Returns once both are let go, or soon after. */
    void end() {
        on = false;
        for (Thread each : new Thread[]{hears, speaks}) try { each.join(300); } catch (InterruptedException stop) { return; }
    }

    @SuppressLint("MissingPermission") // The call screen asks before it answers.
    private void hear() {
        Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO);
        int least = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT);
        AudioRecord microphone;
        // Made for calls: what the speaker plays is taken out of it.
        try {
            microphone = new AudioRecord(MediaRecorder.AudioSource.VOICE_COMMUNICATION, RATE, AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT, Math.max(least, 8 * TURN));
        } catch (IllegalArgumentException | SecurityException none) { return; }
        AcousticEchoCanceler echo = null;
        NoiseSuppressor noise = null;
        try {
            if (microphone.getState() != AudioRecord.STATE_INITIALIZED) return;
            // Phones that don't do it by themselves have it to be turned on.
            if (AcousticEchoCanceler.isAvailable() && (echo = AcousticEchoCanceler.create(microphone.getAudioSessionId())) != null) echo.setEnabled(true);
            if (NoiseSuppressor.isAvailable() && (noise = NoiseSuppressor.create(microphone.getAudioSessionId())) != null) noise.setEnabled(true);
            microphone.startRecording();
            short[] samples = new short[TURN];
            while (on) {
                int read = microphone.read(samples, 0, samples.length);
                if (read < 0) return;
                NativeCallLine.saidNative(samples, read);
            }
        } catch (IllegalStateException taken) { // Another call has the microphone.
        } finally {
            if (echo != null) echo.release();
            if (noise != null) noise.release();
            microphone.release();
        }
    }

    private void speak() {
        Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO);
        int least = AudioTrack.getMinBufferSize(RATE, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT);
        AudioTrack speaker;
        try {
            speaker = new AudioTrack.Builder()
                    .setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
                            .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
                    .setAudioFormat(new AudioFormat.Builder().setSampleRate(RATE).setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
                            .setEncoding(AudioFormat.ENCODING_PCM_16BIT).build())
                    .setBufferSizeInBytes(Math.max(least, 4 * TURN)).setTransferMode(AudioTrack.MODE_STREAM).build();
        } catch (IllegalArgumentException | UnsupportedOperationException none) { return; }
        try {
            speaker.play();
            short[] samples = new short[TURN];
            while (on) {
                NativeCallLine.playNative(samples);
                // Waits until there is room, which keeps the time.
                if (speaker.write(samples, 0, samples.length) < 0) return;
            }
        } catch (IllegalStateException gone) { // Nothing to play on.
        } finally { speaker.release(); }
    }
}
