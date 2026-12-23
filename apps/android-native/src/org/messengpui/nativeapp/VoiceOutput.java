package org.messengpui.nativeapp;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.media.MediaPlayer;
import android.media.PlaybackParams;
import android.os.Handler;
import android.os.Looper;

/** Android's player, sound focus and clock for {@link VoicePlayer}. Plays what is held: nothing is written. */
final class VoiceOutput implements VoicePlayer.Host {
    private static final AudioAttributes SPEECH = new AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build();

    private final Context context;
    private final Handler main = new Handler(Looper.getMainLooper());
    private AudioFocusRequest focus;
    private BroadcastReceiver unplugged;

    VoiceOutput(Context context) { this.context = context.getApplicationContext(); }

    @Override public void later(Runnable task, long delay) { main.postDelayed(task, delay); }
    @Override public void cancel(Runnable task) { main.removeCallbacks(task); }

    /** A call or another app's sound takes the focus, and headphones pulled out would play to the room. */
    @Override public boolean takeSound(Runnable lost) {
        giveSound();
        AudioManager audio = (AudioManager)context.getSystemService(Context.AUDIO_SERVICE);
        AudioFocusRequest wanted = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
                .setAudioAttributes(SPEECH).setWillPauseWhenDucked(true)
                .setOnAudioFocusChangeListener(change -> { if (change < 0) lost.run(); }, main).build();
        if (audio == null || audio.requestAudioFocus(wanted) != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) return false;
        focus = wanted;
        unplugged = new BroadcastReceiver() {
            @Override public void onReceive(Context from, Intent intent) { lost.run(); }
        };
        context.registerReceiver(unplugged, new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY));
        return true;
    }

    @Override public void giveSound() {
        if (unplugged != null) context.unregisterReceiver(unplugged);
        unplugged = null;
        AudioManager audio = (AudioManager)context.getSystemService(Context.AUDIO_SERVICE);
        if (focus != null && audio != null) audio.abandonAudioFocusRequest(focus);
        focus = null;
    }

    @Override public VoicePlayer.Engine engine() { return new Sound(); }

    private static final class Sound implements VoicePlayer.Engine {
        private final MediaPlayer player = new MediaPlayer();
        private float speed = 1;
        private boolean released, failed;

        @Override public void load(MediaData file, Runnable ready, Runnable ended, Runnable broken) {
            Runnable fail = () -> {
                if (released || failed) return;
                failed = true;
                broken.run();
            };
            player.setOnPreparedListener(p -> { if (!released && !failed) ready.run(); });
            player.setOnCompletionListener(p -> { if (!released && !failed) ended.run(); });
            // Handled here: otherwise a damaged file also reports itself as finished.
            player.setOnErrorListener((p, what, extra) -> { fail.run(); return true; });
            try {
                player.setAudioAttributes(SPEECH);
                player.setDataSource(ChatPlayer.source(file));
                player.prepareAsync();
            } catch (Exception unsupported) { fail.run(); }
        }

        @Override public int duration() {
            try { return player.getDuration(); }
            catch (IllegalStateException gone) { return 0; }
        }

        @Override public int position() {
            try { return player.getCurrentPosition(); }
            catch (IllegalStateException gone) { return 0; }
        }

        @Override public boolean start(float wanted) {
            try {
                player.start();
                speed(wanted);
                return true;
            } catch (IllegalStateException gone) { return false; }
        }

        @Override public void pause() {
            try { player.pause(); }
            catch (IllegalStateException gone) { /* Nothing is playing. */ }
        }

        @Override public void seek(int millis) {
            try { player.seekTo(millis, MediaPlayer.SEEK_CLOSEST); }
            catch (IllegalStateException gone) { /* The error listener says so. */ }
        }

        /** Only while playing: on a paused player a new speed also starts it. */
        @Override public void speed(float wanted) {
            if (wanted == speed) return;
            try {
                PlaybackParams params = player.getPlaybackParams().setSpeed(wanted);
                player.setPlaybackParams(params);
                speed = wanted;
            } catch (IllegalStateException | IllegalArgumentException unsupported) { /* The old speed stays. */ }
        }

        @Override public void release() {
            released = true;
            player.release();
        }
    }
}
