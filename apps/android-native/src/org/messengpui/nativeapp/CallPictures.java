package org.messengpui.nativeapp;

import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.Color;
import android.graphics.Outline;
import android.graphics.SurfaceTexture;
import android.media.MediaCodec;
import android.media.MediaFormat;
import android.os.Build;
import android.os.SystemClock;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.Surface;
import android.view.TextureView;
import android.view.View;
import android.view.ViewOutlineProvider;
import android.view.animation.DecelerateInterpolator;
import android.widget.FrameLayout;
import java.nio.ByteBuffer;

/** The pictures of a call that this app carries itself: the other person's, and this side's own in a corner. */
final class CallPictures extends FrameLayout {
    private static final int LARGEST = 1 << 20, LOOK_MS = 500, PENDING_MS = 5, ASK_MS = 500, TAKES_US = 20_000, MOVE_MS = 150;
    private static final int SHORT_DP = 104, LONG_DP = 139, MARGIN_DP = 16;
    /** Where the shapes of picture and screen differ by more, filling the screen would lose too much of the picture. */
    private static final float FITS = 1.8f;

    private final TextureView theirs, mine;
    private final Runnable changed;
    private final Thread reads = new Thread(this::read, "call-pictures");
    private volatile Surface onto;
    private volatile boolean over;
    /** Whether the other person's camera is on, as far as they said. */
    private Boolean shows;
    private volatile boolean came;
    /** Whether this side's camera has shown something yet. */
    private boolean seen;
    private boolean right = true, low, held, small;
    private int wide, high, top, bottom;
    private float fromX, fromY;
    private CallCamera camera;
    private Surface ownScreen;

    /** @param changed runs when {@link #theirs} or {@link #mine} is another */
    CallPictures(Context context, Runnable changed) {
        super(context);
        this.changed = changed;
        setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
        theirs = new TextureView(context);
        theirs.setAlpha(0);
        theirs.setSurfaceTextureListener(new Texture() {
            @Override void there(Surface surface) { onto = surface; }
            // The thread that draws there lets go of its part.
            @Override void gone(SurfaceTexture texture) { onto = null; }
        });
        addView(theirs, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT, Gravity.CENTER));
        mine = new TextureView(context);
        mine.setVisibility(GONE);
        mine.setOutlineProvider(new ViewOutlineProvider() {
            @Override public void getOutline(View view, Outline outline) { outline.setRoundRect(0, 0, view.getWidth(), view.getHeight(), dp(MARGIN_DP)); }
        });
        mine.setSurfaceTextureListener(new Texture() {
            @Override void there(Surface surface) { ownScreen = surface; if (camera != null) camera.show(surface, null); }
            @Override void gone(SurfaceTexture texture) {
                Surface was = ownScreen;
                ownScreen = null;
                if (camera != null) camera.show(null, texture::release); else { if (was != null) was.release(); texture.release(); }
            }
            @Override public void onSurfaceTextureUpdated(SurfaceTexture texture) {
                if (seen || camera == null) return;
                seen = true;
                place(false);
                CallPictures.this.changed.run();
            }
        });
        mine.setOnTouchListener((view, event) -> drag(event));
        addView(mine, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));
    }

    /** The call is open: from now on something can come. */
    void begin() { reads.start(); }

    private abstract static class Texture implements TextureView.SurfaceTextureListener {
        abstract void there(Surface surface);
        abstract void gone(SurfaceTexture texture);
        @Override public void onSurfaceTextureAvailable(SurfaceTexture texture, int width, int height) { there(new Surface(texture)); }
        @Override public void onSurfaceTextureSizeChanged(SurfaceTexture texture, int width, int height) { }
        @Override public boolean onSurfaceTextureDestroyed(SurfaceTexture texture) { gone(texture); return false; }
        @Override public void onSurfaceTextureUpdated(SurfaceTexture texture) { }
    }

    private int dp(int value) { return Math.round(value * getResources().getDisplayMetrics().density); }

    /** This side's camera, or null when it is off. The surface goes with it: it lets go of that. */
    void camera(CallCamera next) {
        if (camera == next) return;
        camera = next;
        if (next != null && ownScreen == null && mine.isAvailable()) ownScreen = new Surface(mine.getSurfaceTexture());
        if (next != null) { if (ownScreen != null) next.show(ownScreen, null); } else ownScreen = null;
        seen = false;
        mine.setVisibility(next == null ? GONE : VISIBLE);
        place(false);
    }

    /** What the other person said of their camera. */
    void shows(boolean on) {
        shows = on;
        if (!on) came = false;
        place(false);
    }

    /** Whether this side sees itself. */
    boolean mine() { return seen; }

    /** Whether there is a picture of the other person. */
    boolean theirs() { return came; }

    /** How much is drawn over at the top and the bottom, in dp. */
    void edges(int top, int bottom) {
        if (this.top == top && this.bottom == bottom) return;
        this.top = top;
        this.bottom = bottom;
        if (!held && small) move(true);
    }

    void end() {
        over = true;
        camera = null;
    }

    private void came(int width, int height) {
        if (over || Boolean.FALSE.equals(shows)) return;
        boolean first = !came;
        came = true;
        wide = width;
        high = height;
        fit();
        if (!first) return;
        place(false);
        changed.run();
    }

    private void place(boolean moves) {
        theirs.setAlpha(came ? 1 : 0);
        // Always there, since what is hidden gets no surface to draw on.
        setBackgroundColor(came || seen ? Color.BLACK : Color.TRANSPARENT);
        small = came;
        // Alone it is all there is to see.
        boolean tall = getHeight() >= getWidth();
        int w = !small ? LayoutParams.MATCH_PARENT : dp(tall ? SHORT_DP : LONG_DP), h = !small ? LayoutParams.MATCH_PARENT : dp(tall ? LONG_DP : SHORT_DP);
        LayoutParams now = (LayoutParams) mine.getLayoutParams();
        if (now.width != w || now.height != h) {
            now.width = w;
            now.height = h;
            mine.setLayoutParams(now);
        }
        mine.setClipToOutline(small);
        move(moves);
    }

    /** To the corner where it belongs. */
    private void move(boolean slowly) {
        LayoutParams size = (LayoutParams) mine.getLayoutParams();
        float x = !small ? 0 : right ? getWidth() - size.width - dp(MARGIN_DP) : dp(MARGIN_DP);
        float y = !small ? 0 : low ? getHeight() - size.height - dp(bottom + MARGIN_DP) : dp(top + MARGIN_DP);
        mine.animate().cancel();
        if (slowly) mine.animate().translationX(x).translationY(y).setDuration(MOVE_MS).setInterpolator(new DecelerateInterpolator());
        else { mine.setTranslationX(x); mine.setTranslationY(y); }
    }

    /** The screen hears of a tap only as long as someone takes it. */
    @SuppressLint("ClickableViewAccessibility") // Nothing is done here, and the keys come back by touch exploration too.
    @Override public boolean onTouchEvent(MotionEvent event) { return true; }

    private boolean drag(MotionEvent event) {
        if (!small) return false;
        switch (event.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
                held = true;
                mine.animate().cancel();
                fromX = event.getRawX() - mine.getTranslationX();
                fromY = event.getRawY() - mine.getTranslationY();
                return true;
            case MotionEvent.ACTION_MOVE:
                mine.setTranslationX(event.getRawX() - fromX);
                mine.setTranslationY(event.getRawY() - fromY);
                return true;
            case MotionEvent.ACTION_UP: case MotionEvent.ACTION_CANCEL:
                held = false;
                right = mine.getTranslationX() + mine.getWidth() / 2f > getWidth() / 2f;
                low = mine.getTranslationY() + mine.getHeight() / 2f > getHeight() / 2f;
                move(true);
                return true;
            default: return true;
        }
    }

    @Override protected void onSizeChanged(int width, int height, int before, int was) {
        super.onSizeChanged(width, height, before, was);
        post(() -> { place(false); fit(); });
    }

    private void fit() {
        int width = getWidth(), height = getHeight();
        if (width == 0 || height == 0 || wide == 0 || high == 0) return;
        float off = (float) wide * height / high / width, scale = Math.max((float) width / wide, (float) height / high);
        if (Math.max(off, 1 / off) > FITS) scale = Math.min((float) width / wide, (float) height / high);
        LayoutParams now = (LayoutParams) theirs.getLayoutParams();
        int w = Math.round(wide * scale), h = Math.round(high * scale);
        if (now.width == w && now.height == h) return;
        now.width = w;
        now.height = h;
        theirs.setLayoutParams(now);
    }

    // ---- the thread that reads them -----------------------------------------------------------

    /** Reads what comes, for as long as the call lasts. After a loss it waits for one that needs none before it. */
    private void read() {
        byte[] picture = new byte[LARGEST];
        long[] about = new long[3];
        MediaCodec decoder = null;
        Surface surface = null;
        MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
        boolean lost = true;
        int pending = 0;
        long asked = 0;
        while (!over) {
            int size = NativeCallLine.pictureNative(picture, about, pending > 0 ? PENDING_MS : LOOK_MS);
            Surface now = onto;
            if (surface != null && surface != now) {
                decoder = close(decoder);
                surface.release();
                surface = null;
                lost = true;
                pending = 0;
            }
            if (now == null) continue;
            surface = now;
            try {
                boolean fresh = size > 0 && about[1] != 0;
                if (fresh) lost = false; else if (size < 0 || size > 0 && about[2] == 0) lost = true;
                if (size != 0 && lost && SystemClock.elapsedRealtime() - asked > ASK_MS) {
                    asked = SystemClock.elapsedRealtime();
                    NativeCallLine.refreshNative();
                }
                if (size > 0 && !lost) {
                    if (decoder == null) decoder = open(surface);
                    int at = decoder.dequeueInputBuffer(TAKES_US);
                    ByteBuffer into = at < 0 ? null : decoder.getInputBuffer(at);
                    if (into != null && into.capacity() >= size) {
                        into.clear();
                        into.put(picture, 0, size);
                        decoder.queueInputBuffer(at, 0, size, about[0], fresh ? MediaCodec.BUFFER_FLAG_KEY_FRAME : 0);
                        pending++;
                    } else {
                        if (at >= 0) decoder.queueInputBuffer(at, 0, 0, 0, 0);
                        lost = true;
                    }
                }
                if (decoder != null) for (int out; (out = decoder.dequeueOutputBuffer(info, 0)) != MediaCodec.INFO_TRY_AGAIN_LATER; ) {
                    if (out < 0) continue;
                    decoder.releaseOutputBuffer(out, true);
                    pending = Math.max(0, pending - 1);
                    tell(decoder.getOutputFormat());
                }
            } catch (java.io.IOException | RuntimeException broken) {
                decoder = close(decoder);
                lost = true;
                pending = 0;
            }
        }
        close(decoder);
        if (surface != null) surface.release();
    }

    private int lastWide, lastHigh;

    private void tell(MediaFormat format) {
        int width = format.getInteger(MediaFormat.KEY_WIDTH), height = format.getInteger(MediaFormat.KEY_HEIGHT);
        if (format.containsKey("crop-right") && format.containsKey("crop-left")) width = format.getInteger("crop-right") - format.getInteger("crop-left") + 1;
        if (format.containsKey("crop-bottom") && format.containsKey("crop-top")) height = format.getInteger("crop-bottom") - format.getInteger("crop-top") + 1;
        if (width == lastWide && height == lastHigh && came) return;
        lastWide = width;
        lastHigh = height;
        int w = width, h = height;
        post(() -> came(w, h));
    }

    private static MediaCodec open(Surface surface) throws java.io.IOException {
        MediaCodec made = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC);
        try {
            MediaFormat format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, 720, 1280);
            format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, LARGEST);
            format.setInteger(MediaFormat.KEY_PRIORITY, 0);
            if (Build.VERSION.SDK_INT >= 30) format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1);
            made.configure(format, surface, null, 0);
            made.start();
            return made;
        } catch (RuntimeException refused) {
            made.release();
            throw refused;
        }
    }

    private static MediaCodec close(MediaCodec decoder) {
        if (decoder != null) decoder.release();
        return null;
    }
}
