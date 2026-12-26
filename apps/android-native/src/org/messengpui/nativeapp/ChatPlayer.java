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

/**
 * Plays verified bytes directly. No file on shared storage, no external player intent. A video fills this view,
 * letterboxed, starts by itself once it can be seen, and hands its controls out for the caller to place; audio
 * keeps its controls here and waits to be started.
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
    /** A video starts once, when it is both prepared and on a surface, unless it was paused first. */
    private boolean starts, visible;
    /** Where to go once it can be seen, or -1. A paused one shows that frame. */
    private int resumeAt = -1;
    private static final int LAST_PICTURE_MS = 250;
    private boolean still;
    private Runnable firstFrame = () -> {}, end = () -> {};
    private int duration;
    /** What comes while it plays, or null. */
    private MediaPieces pieces;
    private Runnable failed;
    private java.util.function.Consumer<Boolean> waiting = waits -> {};
    private int last = -1;
    private boolean waits;
    private final Runnable tick = new Runnable() {
        @Override public void run() {
            if (!prepared || released) return;
            try {
                int now = player.getCurrentPosition();
                if (!scrubbing) update(now);
                // It says that it plays, and stands still: what comes next is not here yet.
                if (pieces != null) waits(player.isPlaying() && now == last);
                last = now;
                if (player.isPlaying()) postDelayed(this, 400);
            } catch (IllegalStateException failed) { unavailable(); }
        }
    };

    static String clock(int millis) { return VoicePlayer.clock(millis); }

    static int clamp(int value, int duration) { return Math.max(0, Math.min(value, duration)); }

    ChatPlayer(Context context, byte[] bytes, boolean video, boolean gif) {
        this(context, source(bytes), video, gif);
    }

    /** Plays what is held, from memory or from its private file. The caller keeps holding it. */
    ChatPlayer(Context context, MediaData data, boolean video, boolean gif) {
        this(context, source(data), video, gif);
    }

    /** Plays a video while it comes. {@code data} is closed with this. */
    ChatPlayer(Context context, MediaPieces data, boolean gif) {
        this(context, source(data), true, gif);
        pieces = data;
    }

    private ChatPlayer(Context context, MediaDataSource media, boolean video, boolean gif) {
        super(context);
        loop = video && gif;
        starts = video;
        setOrientation(VERTICAL);
        panel = video ? new LinearLayout(context) : this;
        panel.setOrientation(video ? HORIZONTAL : VERTICAL);
        if (video) {
            panel.setGravity(android.view.Gravity.CENTER_VERTICAL);
            player.setOnInfoListener((p, what, extra) -> {
                if (what != MediaPlayer.MEDIA_INFO_VIDEO_RENDERING_START || released) return false;
                firstFrame.run();
                return true;
            });
            // A paused video that is taken up again draws its frame without ever starting.
            player.setOnSeekCompleteListener(p -> {
                if (!still || released) return;
                still = false;
                firstFrame.run();
            });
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
        float density = context.getResources().getDisplayMetrics().density;
        int bar = Math.round(48 * density);
        toggle = video ? new Button(context, null, android.R.attr.borderlessButtonStyle) : new Button(context);
        toggle.setText("Loading…");
        toggle.setEnabled(false);
        if (video) {
            toggle.setAllCaps(false);
            toggle.setTextColor(android.graphics.Color.WHITE);
            time.setTextColor(android.graphics.Color.WHITE);
            time.setPadding(0, 0, Math.round(16 * density), 0);
            panel.addView(toggle);
            panel.addView(position, new LayoutParams(0, bar, 1));
            panel.addView(time);
        } else {
            panel.addView(position, new LayoutParams(-1, bar));
            panel.addView(time);
            panel.addView(toggle);
        }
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
                }
                start();
            } catch (IllegalStateException failed) { unavailable(); }
        });
        player.setOnCompletionListener(p -> {
            if (released) return;
            removeCallbacks(tick);
            waits(false);
            finished = true;
            update(duration);
            toggle.setText("Replay");
            end.run();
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
            player.setDataSource(media);
            player.prepareAsync();
        } catch (Exception unsupported) { unavailable(); }
    }

    View controls() { return panel; }

    /** Runs when the video has drawn its first frame. */
    void onFirstFrame(Runnable action) { firstFrame = action; }

    /** Runs when it has played to its end, or cannot go on. */
    void onEnd(Runnable action) { end = action; }

    /** Runs in place of the end when it cannot go on. */
    void onFail(Runnable action) { failed = action; }

    /** Told when it has to wait for more of the video, and when it goes on. */
    void onWait(java.util.function.Consumer<Boolean> action) { waiting = action; }

    private void waits(boolean now) {
        if (waits == now) return;
        waits = now;
        waiting.accept(now);
    }

    /** Goes on after {@link #pause}, at once or when it can. */
    void carryOn() {
        if (released || finished) return;
        starts = true;
        start();
    }

    /** How much of it has played, 0 to 1. */
    float part() { return duration <= 0 ? 0 : position() / (float) duration; }

    private void start() {
        if (!prepared || !visible || released) return;
        if (resumeAt >= 0) {
            int at = clamp(resumeAt, duration);
            resumeAt = -1;
            finished = !starts && !loop && duration > 0 && at >= duration;
            still = !starts;
            // Past its last picture a seek draws nothing, so one that had ended goes to just before it.
            player.seekTo(finished ? Math.max(0, duration - LAST_PICTURE_MS) : at, MediaPlayer.SEEK_CLOSEST);
            update(at);
            if (finished) toggle.setText("Replay");
        }
        if (!starts) return;
        starts = false;
        play();
    }

    /** Where it is, for the player that takes its place. */
    int position() {
        if (resumeAt >= 0) return resumeAt;
        if (released || !prepared) return 0;
        try { return finished ? duration : clamp(player.getCurrentPosition(), duration); }
        catch (IllegalStateException failed) { return 0; }
    }

    /** Whether it plays, or is about to. */
    boolean playing() {
        if (released) return false;
        try { return starts || prepared && player.isPlaying(); }
        catch (IllegalStateException failed) { return false; }
    }

    /** Before it is prepared: take up a video where another player left it. */
    void resume(int position, boolean play) {
        resumeAt = Math.max(0, position);
        starts = play;
    }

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
        starts = false;
        if (released || !prepared) return;
        try {
            if (!player.isPlaying()) return;
            player.pause();
            waits(false);
            removeCallbacks(tick);
            toggle.setText("Play");
        } catch (IllegalStateException failed) { unavailable(); }
    }

    private void display(SurfaceHolder holder) {
        if (released) return;
        visible = holder != null;
        try {
            player.setDisplay(holder);
            start();
        }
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

    static MediaDataSource source(MediaData data) {
        return new MediaDataSource() {
            @Override public long getSize() { return data.length(); }
            @Override public int readAt(long pos, byte[] dest, int offset, int count) {
                return data.readAt(pos, dest, offset, count);
            }
            @Override public void close() {}
        };
    }

    static MediaDataSource source(MediaPieces data) {
        return new MediaDataSource() {
            @Override public long getSize() { return data.length(); }
            @Override public int readAt(long pos, byte[] dest, int offset, int count) { return data.readAt(pos, dest, offset, count); }
            @Override public void close() {}
        };
    }

    private void unavailable() {
        if (released) return;
        toggle.setText("Playback unavailable");
        toggle.setEnabled(false);
        position.setEnabled(false);
        release();
        if (failed != null) failed.run();
        else end.run();
    }

    void release() {
        if (!released) {
            released = true;
            removeCallbacks(tick);
            // First, as the player may be waiting for a piece.
            if (pieces != null) pieces.close();
            player.release();
        }
    }
}
