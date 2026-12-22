package org.messengpui.nativeapp;

import android.content.Context;
import android.media.MediaDataSource;
import android.media.MediaPlayer;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.SeekBar;
import android.widget.TextView;
import java.util.Locale;

/**
 * Plays verified bytes directly. No file on shared storage, no external player intent. A video fills this view,
 * letterboxed, and hands its controls out for the caller to place; audio keeps its controls here.
 */
final class ChatPlayer extends LinearLayout {
    private final MediaPlayer player = new MediaPlayer();
    private final Button toggle;
    private final TextView time;
    private final SeekBar position;
    private final boolean loop;
    private final LinearLayout panel;
    private SurfaceView surface;
    private int videoWidth, videoHeight;
    private boolean released, prepared, scrubbing, finished;
    private int duration;
    private final Runnable tick = new Runnable() {
        @Override public void run() {
            if (!prepared || released) return;
            try {
                if (!scrubbing) update(player.getCurrentPosition());
                if (player.isPlaying()) postDelayed(this, 400);
            } catch (IllegalStateException failed) { unavailable(); }
        }
    };

    static String clock(int millis) {
        int seconds = Math.max(0, millis) / 1000;
        return String.format(Locale.ROOT, "%d:%02d", seconds / 60, seconds % 60);
    }

    static int clamp(int value, int duration) { return Math.max(0, Math.min(value, duration)); }

    ChatPlayer(Context context, byte[] bytes, boolean video, boolean gif) {
        super(context);
        loop = video && gif;
        setOrientation(VERTICAL);
        panel = video ? new LinearLayout(context) : this;
        panel.setOrientation(VERTICAL);
        if (video) {
            setGravity(android.view.Gravity.CENTER);
            surface = new SurfaceView(context);
            addView(surface, new LayoutParams(-1, -1));
            surface.getHolder().addCallback(new SurfaceHolder.Callback() {
                public void surfaceCreated(SurfaceHolder holder) { display(holder); }
                public void surfaceChanged(SurfaceHolder holder, int format, int w, int h) {}
                public void surfaceDestroyed(SurfaceHolder holder) { display(null); }
            });
            player.setOnVideoSizeChangedListener((p, width, height) -> {
                if (released || width <= 0 || height <= 0) return;
                videoWidth = width;
                videoHeight = height;
                surface.getHolder().setFixedSize(width, height);
                letterbox();
            });
        }
        time = new TextView(context);
        time.setGravity(android.view.Gravity.CENTER);
        position = new SeekBar(context);
        position.setContentDescription("Playback position");
        position.setEnabled(false);
        // Tall enough to press: the bare bar is thinner than a finger.
        panel.addView(position, new LayoutParams(-1,
                Math.round(48 * context.getResources().getDisplayMetrics().density)));
        panel.addView(time);
        toggle = new Button(context);
        toggle.setText("Loading…");
        toggle.setEnabled(false);
        panel.addView(toggle);
        player.setOnErrorListener((p,what,extra) -> { unavailable(); return true; });
        player.setOnPreparedListener(p -> {
            if (released) return;
            try {
                prepared = true;
                duration = Math.max(0, p.getDuration());
                position.setMax(duration);
                position.setEnabled(duration > 0);
                update(0);
                toggle.setText("Play");
                toggle.setEnabled(true);
                if (loop) {
                    p.setVolume(0,0);
                    p.setLooping(true);
                    play();
                }
            } catch (IllegalStateException failed) { unavailable(); }
        });
        player.setOnCompletionListener(p -> {
            if (released) return;
            removeCallbacks(tick);
            finished = true;
            update(duration);
            toggle.setText("Replay");
        });
        position.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            public void onStartTrackingTouch(SeekBar bar) { scrubbing = true; }
            public void onProgressChanged(SeekBar bar, int value, boolean fromUser) {
                if (!fromUser || released || !prepared) return;
                showTime(value);
                if (!scrubbing) seek(value); // keyboard or accessibility action
            }
            public void onStopTrackingTouch(SeekBar bar) { scrubbing = false; seek(bar.getProgress()); }
        });
        toggle.setOnClickListener(v -> {
            if (released || !prepared) return;
            try {
                if (player.isPlaying()) pause();
                else play();
            } catch (IllegalStateException failed) { unavailable(); }
        });
        try {
            player.setDataSource(source(bytes));
            player.prepareAsync();
        } catch (Exception unsupported) { unavailable(); }
    }

    View controls() { return panel; }

    @Override protected void onSizeChanged(int width, int height, int oldWidth, int oldHeight) {
        // A size set during this layout pass would be ignored.
        post(this::letterbox);
    }

    private void letterbox() {
        if (surface == null || videoWidth <= 0 || getWidth() <= 0 || getHeight() <= 0) return;
        int[] size = ViewerMath.fit(videoWidth, videoHeight, getWidth(), getHeight());
        surface.setLayoutParams(new LayoutParams(size[0], size[1]));
    }

    void pause() {
        if (released || !prepared) return;
        try {
            if (!player.isPlaying()) return;
            player.pause();
            removeCallbacks(tick);
            toggle.setText("Play");
        } catch (IllegalStateException failed) { unavailable(); }
    }

    private void display(SurfaceHolder holder) {
        if (released) return;
        try { player.setDisplay(holder); }
        catch (IllegalStateException failed) { unavailable(); }
    }

    private void showTime(int value) {
        String next = clock(value) + " / " + clock(duration);
        if (!next.contentEquals(time.getText())) time.setText(next);
    }

    private void update(int value) {
        int current = clamp(value, duration);
        position.setProgress(current);
        showTime(current);
    }

    private void seek(int value) {
        if (!prepared || released || duration <= 0) return;
        try {
            player.seekTo(clamp(value, duration), MediaPlayer.SEEK_CLOSEST);
            if (finished) toggle.setText("Play");
            finished = false;
        } catch (IllegalStateException failed) { unavailable(); }
    }

    private void play() {
        if (finished) player.seekTo(0);
        finished = false;
        player.start();
        toggle.setText("Pause");
        removeCallbacks(tick);
        post(tick);
    }

    static MediaDataSource source(byte[] bytes) {
        return new MediaDataSource() {
            @Override public long getSize() { return bytes.length; }
            @Override public int readAt(long pos, byte[] dest, int offset, int count) {
                if (count == 0) return 0;
                if (pos < 0 || pos >= bytes.length) return -1;
                int read = Math.min(count,bytes.length - (int)pos);
                System.arraycopy(bytes,(int)pos,dest,offset,read);
                return read;
            }
            @Override public void close() {}
        };
    }

    private void unavailable() {
        if (released) return;
        toggle.setText("Playback unavailable");
        toggle.setEnabled(false);
        position.setEnabled(false);
        release();
    }

    void release() {
        if (!released) {
            released = true;
            removeCallbacks(tick);
            player.release();
        }
    }
}
