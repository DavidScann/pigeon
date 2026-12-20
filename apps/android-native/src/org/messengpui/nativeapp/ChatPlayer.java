package org.messengpui.nativeapp;

import android.content.Context;
import android.media.MediaDataSource;
import android.media.MediaPlayer;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.widget.Button;
import android.widget.LinearLayout;

/** Plays verified bytes directly. No file on shared storage, no external player intent. */
final class ChatPlayer extends LinearLayout {
    private final MediaPlayer player = new MediaPlayer();
    private final Button toggle;
    private boolean released;

    ChatPlayer(Context context, byte[] bytes, boolean video) {
        super(context);
        setOrientation(VERTICAL);
        if (video) {
            SurfaceView surface = new SurfaceView(context);
            addView(surface, new LayoutParams(-1, Math.round(220 * context.getResources().getDisplayMetrics().density)));
            surface.getHolder().addCallback(new SurfaceHolder.Callback() {
                public void surfaceCreated(SurfaceHolder holder) { if (!released) player.setDisplay(holder); }
                public void surfaceChanged(SurfaceHolder holder, int format, int w, int h) {}
                public void surfaceDestroyed(SurfaceHolder holder) { if (!released) player.setDisplay(null); }
            });
        }
        toggle = new Button(context);
        toggle.setText("Loading…");
        toggle.setEnabled(false);
        addView(toggle);
        player.setOnErrorListener((p,what,extra) -> { unavailable(); return true; });
        player.setOnPreparedListener(p -> {
            if (released) return;
            toggle.setText("Play");
            toggle.setEnabled(true);
        });
        player.setOnCompletionListener(p -> toggle.setText("Play"));
        toggle.setOnClickListener(v -> {
            if (released) return;
            if (player.isPlaying()) { player.pause(); toggle.setText("Play"); }
            else { player.start(); toggle.setText("Pause"); }
        });
        try {
            player.setDataSource(source(bytes));
            player.prepareAsync();
        } catch (Exception unsupported) { unavailable(); }
    }

    static MediaDataSource source(byte[] bytes) {
        return new MediaDataSource() {
                @Override public long getSize() { return bytes.length; }
                @Override public int readAt(long pos, byte[] dest, int offset, int count) {
                    if (pos < 0 || pos >= bytes.length) return -1;
                    int read = Math.min(count,bytes.length - (int)pos);
                    System.arraycopy(bytes,(int)pos,dest,offset,read);
                    return read;
                }
                @Override public void close() {}
            };
    }

    private void unavailable() {
        toggle.setText("Playback unavailable");
        toggle.setEnabled(false);
        release();
    }

    void release() {
        if (!released) { released = true; player.release(); }
    }
}
