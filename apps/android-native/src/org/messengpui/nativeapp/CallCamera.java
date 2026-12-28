package org.messengpui.nativeapp;

import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.SurfaceTexture;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.hardware.display.DisplayManager;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaFormat;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Range;
import android.util.Size;
import android.view.Display;
import android.view.Surface;
import java.nio.ByteBuffer;
import java.util.Collections;

/**
 * The camera of a call that this app carries itself. Each picture is drawn twice: for this side's own screen, as in a
 * mirror, and for the other person, encoded. All of it happens on one thread.
 */
final class CallCamera {
    // Fresh pictures are many times as large and hold up those after them, so they come only when asked for.
    private static final int WIDTH = 1280, HEIGHT = 720, MOST_A_SECOND = 30, KEY_SECONDS = 3_600, LOOK_FRAMES = 15;
    /** Until the connection has shown how much gets through. */
    private static final int FIRST_RATE = 600_000, LEAST_RATE = 100_000, MOST_RATE = 2_500_000;
    /** From how many bits a second on the short side has so many lines. */
    private static final int[][] SIZES = {{0, 368, 640}, {400_000, 544, 960}, {1_100_000, 720, 1280}};

    /** One clock for the whole call, however often the camera goes off and on. */
    private static final long SINCE = System.nanoTime();

    private final CameraManager cameras;
    private final Display display;
    /** Told on the camera's thread when it can't go on. */
    private final Runnable failed;
    private final HandlerThread thread = new HandlerThread("call-camera");
    private final Handler own;

    private boolean front = true, over;
    private int turn;
    private CameraDevice device;
    private CameraCaptureSession session;
    private CallPainter painter;
    private SurfaceTexture taken;
    private Surface target;
    /** This side's own screen, or null. */
    private Surface screen;

    private volatile boolean sends;
    private MediaCodec encoder;
    private Surface encodes;
    private byte[] picture = new byte[1 << 16], head = new byte[0];
    private int width, height, rate, tier = 1, frames;

    CallCamera(Context context, Runnable failed) {
        this.failed = failed;
        cameras = context.getSystemService(CameraManager.class);
        display = context.getSystemService(DisplayManager.class).getDisplay(Display.DEFAULT_DISPLAY);
        thread.start();
        own = new Handler(thread.getLooper());
        own.post(this::begin);
    }

    /** From now on the other person gets the pictures too. */
    void send() { sends = true; }

    /** To the camera on the other side of the phone. */
    void flip() {
        own.post(() -> {
            if (over) return;
            front = !front;
            shut();
            open(true);
        });
    }

    /** Where this side sees itself. {@code gone} runs once the one before is not used any more. */
    void show(Surface next, Runnable gone) {
        boolean runs = own.post(() -> {
            if (painter != null && screen != null) painter.forget(screen);
            if (screen != null) screen.release();
            screen = over ? null : next;
            if (gone != null) gone.run();
        });
        if (!runs && gone != null) gone.run();
    }

    /** Lets go of everything, soon. */
    void end() {
        own.post(() -> {
            if (over) return;
            over = true;
            shut();
            stopEncoder();
            if (target != null) target.release();
            if (taken != null) taken.release();
            if (painter != null) painter.end();
            if (screen != null) screen.release();
            screen = null;
            thread.quitSafely();
        });
    }

    private void begin() {
        try {
            painter = new CallPainter();
            taken = new SurfaceTexture(painter.texture());
            taken.setOnFrameAvailableListener(texture -> frame(), own);
            target = new Surface(taken);
            open(true);
        } catch (RuntimeException broken) { fail(); }
    }

    private void fail() {
        if (over) return;
        shut();
        failed.run();
    }

    private void shut() {
        turn++;
        if (session != null) session.close();
        if (device != null) device.close();
        session = null;
        device = null;
    }

    /** The camera on this side, or any other. */
    private String find() throws CameraAccessException {
        String any = null;
        for (String id : cameras.getCameraIdList()) {
            Integer facing = cameras.getCameraCharacteristics(id).get(CameraCharacteristics.LENS_FACING);
            if (facing != null && facing == (front ? CameraCharacteristics.LENS_FACING_FRONT : CameraCharacteristics.LENS_FACING_BACK)) return id;
            if (any == null) any = id;
        }
        return any;
    }

    @SuppressLint("MissingPermission") // The call screen asks before it turns the camera on.
    private void open(boolean again) {
        int now = ++turn;
        try {
            String id = find();
            if (id == null) { fail(); return; }
            CameraCharacteristics about = cameras.getCameraCharacteristics(id);
            Integer facing = about.get(CameraCharacteristics.LENS_FACING);
            front = facing != null && facing == CameraCharacteristics.LENS_FACING_FRONT;
            Size size = size(about);
            Integer sensor = about.get(CameraCharacteristics.SENSOR_ORIENTATION);
            painter.takes(size.getWidth(), size.getHeight(), sensor == null ? 90 : sensor, front);
            taken.setDefaultBufferSize(size.getWidth(), size.getHeight());
            cameras.openCamera(id, new CameraDevice.StateCallback() {
                @Override public void onOpened(CameraDevice opened) {
                    if (over || now != turn) { opened.close(); return; }
                    device = opened;
                    film(about, now);
                }
                @Override public void onDisconnected(CameraDevice gone) { gone.close(); if (now == turn) fail(); }
                @Override public void onError(CameraDevice gone, int error) {
                    gone.close();
                    if (over || now != turn) return;
                    device = null;
                    // The one before may need a moment to let go.
                    if (again) own.postDelayed(() -> { if (!over && now == turn) open(false); }, 300); else fail();
                }
            }, own);
        } catch (CameraAccessException | RuntimeException refused) {
            if (again) own.postDelayed(() -> { if (!over && now == turn) open(false); }, 300); else fail();
        }
    }

    /** What is nearest to {@link #WIDTH} times {@link #HEIGHT}, of the same shape if there is one. */
    private static Size size(CameraCharacteristics about) {
        StreamConfigurationMap map = about.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
        Size[] all = map == null ? null : map.getOutputSizes(SurfaceTexture.class);
        Size best = new Size(WIDTH, HEIGHT);
        double least = Double.MAX_VALUE;
        if (all != null) for (Size one : all) {
            double off = Math.abs((double) one.getWidth() * one.getHeight() / (WIDTH * HEIGHT) - 1)
                    + 4 * Math.abs((double) one.getWidth() / one.getHeight() - (double) WIDTH / HEIGHT);
            if (off < least) { least = off; best = one; }
        }
        return best;
    }

    @SuppressWarnings("deprecation") // The newer way needs Android 9.
    private void film(CameraCharacteristics about, int now) {
        try {
            CaptureRequest.Builder request = device.createCaptureRequest(CameraDevice.TEMPLATE_RECORD);
            request.addTarget(target);
            request.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO);
            Range<Integer> speed = speed(about.get(CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES));
            if (speed != null) request.set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, speed);
            device.createCaptureSession(Collections.singletonList(target), new CameraCaptureSession.StateCallback() {
                @Override public void onConfigured(CameraCaptureSession made) {
                    if (over || now != turn) return;
                    session = made;
                    try { made.setRepeatingRequest(request.build(), null, own); } catch (CameraAccessException | RuntimeException gone) { fail(); }
                }
                @Override public void onConfigureFailed(CameraCaptureSession made) { if (now == turn) fail(); }
            }, own);
        } catch (CameraAccessException | RuntimeException gone) { fail(); }
    }

    /** Up to {@link #MOST_A_SECOND}, and fewer in the dark. */
    private static Range<Integer> speed(Range<Integer>[] all) {
        Range<Integer> best = null;
        if (all != null) for (Range<Integer> one : all)
            if (one.getUpper() <= MOST_A_SECOND && (best == null || one.getUpper() > best.getUpper()
                    || one.getUpper().equals(best.getUpper()) && one.getLower() < best.getLower() && one.getLower() >= 10)) best = one;
        return best;
    }

    private void frame() {
        if (over) return;
        try {
            painter.take(taken, display.getRotation());
            // The camera before this one may still have it for a moment.
            if (screen != null && !painter.paint(screen, painter.front(), 0)) painter.forget(screen);
        } catch (RuntimeException broken) { fail(); return; }
        if (!sends) return;
        try {
            if (frames++ % LOOK_FRAMES == 0) look();
            // Fresh ones are asked for one at a time, however many are missed.
            if (NativeCallLine.wantsFreshNative() && encoder != null) set(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0);
            boolean tall = painter.tall();
            if (encoder == null || tall != height > width) startEncoder(tall);
            painter.paint(encodes, false, System.nanoTime() - SINCE);
        } catch (java.io.IOException | RuntimeException broken) { stopEncoder(); fail(); }
    }

    private void set(String what, int value) {
        Bundle change = new Bundle();
        change.putInt(what, value);
        encoder.setParameters(change);
    }

    /** Fits the pictures to what gets through, with some room: what does not fit waits, and is seen late. */
    private void look() {
        int gets = NativeCallLine.rateNative(), next = gets <= 0 ? FIRST_RATE : Math.max(LEAST_RATE, Math.min(MOST_RATE, gets * 4 / 5));
        int fits = 0;
        // Back to a larger size only with some room, or it would go back and forth.
        for (int at = 1; at < SIZES.length; at++) if (next >= SIZES[at][0] * (at > tier ? 5L : 4L) / 4) fits = at;
        if (fits != tier) { tier = fits; rate = next; stopEncoder(); return; }
        if (Math.abs(next - rate) * 10L < rate) return;
        rate = next;
        if (encoder != null) set(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, rate);
    }

    private void startEncoder(boolean tall) throws java.io.IOException {
        stopEncoder();
        int[] size = SIZES[tier];
        width = tall ? size[1] : size[2];
        height = tall ? size[2] : size[1];
        MediaFormat format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height);
        format.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
        format.setInteger(MediaFormat.KEY_BIT_RATE, rate);
        format.setInteger(MediaFormat.KEY_FRAME_RATE, MOST_A_SECOND);
        format.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, KEY_SECONDS);
        format.setInteger(MediaFormat.KEY_PRIORITY, 0);
        format.setInteger(MediaFormat.KEY_LATENCY, 1);
        if (Build.VERSION.SDK_INT >= 29) format.setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0);
        MediaCodec made = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC);
        try {
            MediaCodecInfo.EncoderCapabilities can = made.getCodecInfo().getCapabilitiesForType(MediaFormat.MIMETYPE_VIDEO_AVC).getEncoderCapabilities();
            if (can.isBitrateModeSupported(MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR))
                format.setInteger(MediaFormat.KEY_BITRATE_MODE, MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR);
            // What the calls speak: the simplest kind.
            format.setInteger(MediaFormat.KEY_PROFILE, MediaCodecInfo.CodecProfileLevel.AVCProfileBaseline);
            format.setInteger(MediaFormat.KEY_LEVEL, MediaCodecInfo.CodecProfileLevel.AVCLevel31);
            made.setCallback(new Encoded(), own);
            made.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
            encodes = made.createInputSurface();
            made.start();
            encoder = made;
        } catch (RuntimeException refused) {
            made.release();
            throw refused;
        }
    }

    private void stopEncoder() {
        if (encodes != null) { painter.forget(encodes); encodes.release(); }
        if (encoder != null) encoder.release();
        encodes = null;
        encoder = null;
    }

    private final class Encoded extends MediaCodec.Callback {
        @Override public void onInputBufferAvailable(MediaCodec codec, int index) { /* It takes from its surface. */ }
        @Override public void onOutputFormatChanged(MediaCodec codec, MediaFormat format) { /* Comes with the pictures too. */ }
        @Override public void onError(MediaCodec codec, MediaCodec.CodecException error) { if (codec == encoder) { stopEncoder(); fail(); } }
        @Override public void onOutputBufferAvailable(MediaCodec codec, int index, MediaCodec.BufferInfo info) {
            if (codec != encoder) return;
            try {
                ByteBuffer from = codec.getOutputBuffer(index);
                if (from != null && info.size > 0) {
                    from.position(info.offset);
                    if ((info.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0) {
                        head = new byte[info.size];
                        from.get(head);
                    } else tell(from, info);
                }
                codec.releaseOutputBuffer(index, false);
            } catch (IllegalStateException broken) { stopEncoder(); fail(); }
        }
    }

    /** One that needs none before it also says how to read all that come after. */
    private void tell(ByteBuffer from, MediaCodec.BufferInfo info) {
        int before = (info.flags & MediaCodec.BUFFER_FLAG_KEY_FRAME) != 0 ? head.length : 0, size = before + info.size;
        if (picture.length < size) picture = new byte[size * 3 / 2];
        System.arraycopy(head, 0, picture, 0, before);
        from.get(picture, before, info.size);
        NativeCallLine.showNative(picture, size, info.presentationTimeUs);
    }
}
