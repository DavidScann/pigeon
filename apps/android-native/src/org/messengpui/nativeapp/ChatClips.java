package org.messengpui.nativeapp;

import android.graphics.ImageDecoder;
import android.graphics.SurfaceTexture;
import android.graphics.drawable.AnimatedImageDrawable;
import android.graphics.drawable.Drawable;
import android.media.MediaPlayer;
import android.view.Surface;
import android.view.TextureView;
import android.view.View;
import android.view.ViewGroup;
import android.widget.ImageView;
import android.widget.LinearLayout;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.Arrays;

/** The two kinds of moving picture in a chat row, drawn in place of the row's still. API 28 and later. */
final class ChatClips {
    private ChatClips() {}

    /**
     * An animated GIF or WebP, or null when the file has one frame or cannot be read. The decoder reads
     * {@code file} for as long as it lives; it is wiped when the picture stops.
     */
    static ChatMotion.Mover picture(ImageView view, byte[] file) { return picture(view, file, ChatMotion.EDGE); }

    /** {@code room} is how large it is drawn: a file at least twice as large is read at a fraction of its size. */
    static ChatMotion.Mover picture(ImageView view, byte[] file, int room) {
        Drawable decoded;
        try {
            decoded = ImageDecoder.decodeDrawable(ImageDecoder.createSource(ByteBuffer.wrap(file)), (decoder, info, from) -> {
                int width = info.getSize().getWidth(), height = info.getSize().getHeight();
                if (width > ChatMotion.MAX_SOURCE_EDGE || height > ChatMotion.MAX_SOURCE_EDGE) {
                    throw new IllegalArgumentException();
                }
                int edge = Math.max(width, height);
                int sample = room == ChatMotion.EDGE ? (edge + room - 1) / room : edge / room;
                if (sample > 1) decoder.setTargetSampleSize(sample);
            });
        } catch (IOException | RuntimeException undecodable) { decoded = null; }
        if (!(decoded instanceof AnimatedImageDrawable)) {
            Arrays.fill(file, (byte)0);
            return null;
        }
        AnimatedImageDrawable moving = (AnimatedImageDrawable)decoded;
        moving.setRepeatCount(AnimatedImageDrawable.REPEAT_INFINITE);
        return new ChatMotion.Mover() {
            private Drawable still;

            @Override public void start() {
                still = view.getDrawable();
                view.setImageDrawable(moving);
                moving.start();
            }

            @Override public void stop() {
                moving.stop();
                if (view.getDrawable() == moving) view.setImageDrawable(still);
                still = null;
                Arrays.fill(file, (byte)0);
            }
        };
    }

    /** The first frame of a video as a JPEG no larger than {@code edge} on a side, or null when it has none. */
    static byte[] still(byte[] file, int edge) {
        android.media.MediaMetadataRetriever meta = new android.media.MediaMetadataRetriever();
        try {
            meta.setDataSource(ChatPlayer.source(file));
            android.graphics.Bitmap frame = meta.getFrameAtTime(0);
            if (frame == null) return null;
            float scale = Math.min(1, edge / (float)Math.max(frame.getWidth(), frame.getHeight()));
            android.graphics.Bitmap small = scale == 1 ? frame : android.graphics.Bitmap.createScaledBitmap(frame,
                    Math.max(1, Math.round(frame.getWidth() * scale)), Math.max(1, Math.round(frame.getHeight() * scale)), true);
            java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
            boolean made = small.compress(android.graphics.Bitmap.CompressFormat.JPEG, 90, out);
            return made ? out.toByteArray() : null;
        } catch (RuntimeException unreadable) {
            return null;
        } finally {
            try { meta.release(); }
            catch (Exception ignored) { /* Android 10 and later declare it. */ }
        }
    }

    /**
     * A GIF sent as a silent looping video, on a texture laid exactly over the still and taking no height of its
     * own. The player reads {@code file}, which is wiped once it lets go.
     */
    static ChatMotion.Mover video(ImageView view, byte[] file) {
        return new ChatMotion.Mover() {
            private TextureView screen;
            private MediaPlayer player;
            private Drawable mark;

            @Override public void start() {
                if (!(view.getParent() instanceof LinearLayout) || view.getWidth() <= 0) return;
                LinearLayout row = (LinearLayout)view.getParent();
                screen = new TextureView(view.getContext());
                screen.setTag(ChatMotion.OVERLAY);
                screen.setOpaque(false);
                screen.setOutlineProvider(view.getOutlineProvider());
                screen.setClipToOutline(view.getClipToOutline());
                screen.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
                screen.setSurfaceTextureListener(new TextureView.SurfaceTextureListener() {
                    @Override public void onSurfaceTextureAvailable(SurfaceTexture texture, int width, int height) {
                        play(texture);
                    }
                    @Override public void onSurfaceTextureSizeChanged(SurfaceTexture texture, int width, int height) {}
                    @Override public boolean onSurfaceTextureDestroyed(SurfaceTexture texture) {
                        release();
                        return true;
                    }
                    /** The first frame covers the still and its play mark. */
                    @Override public void onSurfaceTextureUpdated(SurfaceTexture texture) {
                        if (mark == null && player != null) {
                            mark = view.getForeground();
                            view.setForeground(null);
                        }
                    }
                });
                LinearLayout.LayoutParams over = new LinearLayout.LayoutParams(view.getWidth(), view.getHeight());
                over.topMargin = -view.getHeight();
                row.addView(screen, row.indexOfChild(view) + 1, over);
            }

            private void play(SurfaceTexture texture) {
                release();
                try {
                    player = new MediaPlayer();
                    Surface surface = new Surface(texture);
                    player.setSurface(surface);
                    surface.release();
                    player.setVolume(0, 0);
                    player.setLooping(true);
                    player.setOnPreparedListener(MediaPlayer::start);
                    player.setOnErrorListener((p, what, extra) -> { release(); return true; });
                    player.setDataSource(ChatPlayer.source(file));
                    player.prepareAsync();
                } catch (Exception unsupported) { release(); }
            }

            private void release() {
                if (player != null) player.release();
                player = null;
                if (mark != null) view.setForeground(mark);
                mark = null;
            }

            @Override public void stop() {
                release();
                if (screen != null) {
                    screen.setSurfaceTextureListener(null);
                    if (screen.getParent() instanceof ViewGroup) ((ViewGroup)screen.getParent()).removeView(screen);
                }
                screen = null;
                Arrays.fill(file, (byte)0);
            }
        };
    }
}
