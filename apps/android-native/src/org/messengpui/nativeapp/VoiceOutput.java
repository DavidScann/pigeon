package org.messengpui.nativeapp;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.media.MediaDataSource;
import android.media.MediaPlayer;
import android.media.PlaybackParams;
import android.os.Handler;
import android.os.Looper;

/** Android's player, sound focus and clock for {@link VoicePlayer} and {@link NoteSong}. Plays what is held: nothing is written. */
final class VoiceOutput implements VoicePlayer.Host {
    private final AudioAttributes kind;
    private final Context context;
    private final Handler main = new Handler(Looper.getMainLooper());
    private AudioFocusRequest focus;
    private BroadcastReceiver unplugged;

    VoiceOutput(Context context) { this(context, AudioAttributes.CONTENT_TYPE_SPEECH); }

    private VoiceOutput(Context context, int content) {
        this.context = context.getApplicationContext();
        kind = new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(content).build();
    }

    static VoiceOutput music(Context context) { return new VoiceOutput(context, AudioAttributes.CONTENT_TYPE_MUSIC); }

    @Override public void later(Runnable task, long delay) { main.postDelayed(task, delay); }
    @Override public void cancel(Runnable task) { main.removeCallbacks(task); }

    /** A call or another app's sound takes the focus, and headphones pulled out would play to the room. */
    @Override public boolean takeSound(Runnable lost) {
        giveSound();
        AudioManager audio = (AudioManager)context.getSystemService(Context.AUDIO_SERVICE);
        AudioFocusRequest wanted = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
                .setAudioAttributes(kind).setWillPauseWhenDucked(true)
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

    @Override public VoicePlayer.Engine engine() { return sound(); }

    Sound sound() { return new Sound(kind); }

    static final class Sound implements VoicePlayer.Engine {
        private final MediaPlayer player = new MediaPlayer();
        private final AudioAttributes kind;
        private float speed = 1;
        private boolean released, failed;

        private Sound(AudioAttributes kind) { this.kind = kind; }

        @Override public void load(MediaData file, Runnable ready, Runnable ended, Runnable broken) {
            load(ChatPlayer.source(file), ready, ended, broken);
        }

        /** Plays what comes piece by piece. Close {@code song} before this is released. */
        void load(SongPieces song, Runnable ready, Runnable ended, Runnable broken) {
            load(new MediaDataSource() {
                @Override public long getSize() { return song.length(); }
                @Override public int readAt(long at, byte[] into, int offset, int count) { return song.readAt(at, into, offset, count); }
                @Override public void close() {}
            }, ready, ended, broken);
        }

        private void load(MediaDataSource source, Runnable ready, Runnable ended, Runnable broken) {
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
                player.setAudioAttributes(kind);
                player.setDataSource(source);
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
