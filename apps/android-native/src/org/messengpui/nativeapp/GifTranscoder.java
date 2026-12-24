package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Movie;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaFormat;
import android.media.MediaMuxer;
import android.os.Build;
import android.view.Surface;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.nio.ByteBuffer;

/**
 * Converts GIF bytes to a short H.264 MP4 so the encrypted client can send a GIF the way Messenger's own
 * clients do (an MP4 flagged as a looping GIF). Everything here is an implementation choice, not a
 * measured match to Messenger: the frame size, rate and bitrate are the limits in {@link #MAX_EDGE},
 * {@link #FPS} and {@link #BITRATE}. Call {@link #transcode} off the main thread; it deletes its
 * temporary file in every outcome and fails closed with a {@link Failure} the caller can show.
 */
final class GifTranscoder {
    static final int MAX_EDGE = 480, FPS = 15, BITRATE = 1_000_000, MAX_DURATION_MS = 20_000;
    static final long TIMEOUT_MS = 15_000;

    /** A refusal whose message is safe to show; it never carries file names or content. */
    static final class Failure extends IOException {
        private static final long serialVersionUID = 1L;
        Failure(String message) { super(message); }
    }

    /**
     * The converted clip. {@code thumbnail} is a JPEG of the first frame, {@code preview} that frame at the video's
     * size (the caller owns it); the width and height are those of the video.
     */
    static final class Result {
        final byte[] mp4, thumbnail;
        final Bitmap preview;
        final int width, height;
        Result(byte[] mp4, int width, int height, byte[] thumbnail, Bitmap preview) {
            this.mp4 = mp4; this.width = width; this.height = height; this.thumbnail = thumbnail; this.preview = preview;
        }
    }

    private GifTranscoder() { }

    /** True when the bytes start with a GIF signature. The picker's mime type is not trusted for this. */
    static boolean isGif(byte[] data) {
        return data != null && data.length > 10 && data[0] == 'G' && data[1] == 'I' && data[2] == 'F' && data[3] == '8'
                && (data[4] == '7' || data[4] == '9') && data[5] == 'a';
    }

    /** Output size: the long edge at most {@link #MAX_EDGE} (never enlarged), both sides even and at least 2. */
    static int[] fit(int width, int height) {
        if (width <= 0 || height <= 0) return null;
        double scale = Math.min(1.0, (double) MAX_EDGE / Math.max(width, height));
        return new int[]{even(width * scale), even(height * scale)};
    }

    private static int even(double value) {
        int rounded = (int) Math.round(value);
        return Math.max(2, rounded - (rounded & 1));
    }

    /** Frames to render for a clip of this length; a still image gets one second so the video has motion. */
    static int frameCount(int durationMs) {
        int ms = durationMs <= 0 ? 1000 : durationMs;
        return Math.max(2, (int) (((long) ms * FPS + 999) / 1000));
    }

    /** The clock for frame {@code index}, in microseconds. Used by the encoder and muxer. */
    static long frameTimeUs(int index) { return index * 1_000_000L / FPS; }

    static long endTimeUs(int durationMs) {
        return durationMs > 0 ? durationMs * 1000L : 1_000_000L;
    }

    // Each sample has to start before the explicit MP4 end marker, including
    // the second frame of a GIF shorter than a single sampling interval.
    static long sampleTimeUs(int index, int durationMs) {
        return Math.min(frameTimeUs(index), endTimeUs(durationMs) - 1);
    }

    /** The point inside the GIF to draw for frame {@code index}; wraps nothing, a still image stays at 0. */
    static int movieTimeMs(int index, int durationMs) {
        return durationMs <= 0 ? 0 : (int) Math.min(durationMs - 1L, frameTimeUs(index) / 1000);
    }

    /** Bound the logical canvas before passing the file to a decoder that may allocate it at full size. */
    static boolean supportedCanvas(byte[] gif) {
        if (!isGif(gif)) return false;
        int width = (gif[6] & 255) | ((gif[7] & 255) << 8);
        int height = (gif[8] & 255) | ((gif[9] & 255) << 8);
        return width > 0 && height > 0 && width <= 4096 && height <= 4096 && (long)width * height <= 4_194_304;
    }

    static Result transcode(Context context, byte[] gif) throws IOException {
        if (Build.VERSION.SDK_INT < 26) throw new Failure("GIFs need a newer Android version");
        if (!isGif(gif)) throw new Failure("This is not a GIF");
        if (!supportedCanvas(gif)) throw new Failure("This GIF has invalid or oversized dimensions");
        long deadline = System.nanoTime() + TIMEOUT_MS * 1_000_000L;
        Movie movie;
        try { movie = Movie.decodeByteArray(gif, 0, gif.length); }
        catch (RuntimeException broken) { movie = null; }
        if (movie == null || movie.width() <= 0 || movie.height() <= 0) throw new Failure("Could not read this GIF");
        int duration = movie.duration();
        if (duration > MAX_DURATION_MS) throw new Failure("GIF is longer than 20 seconds");
        int[] size = fit(movie.width(), movie.height());
        if (size == null) throw new Failure("Could not read this GIF");
        File temporary = null;
        Bitmap first = null;
        try {
            temporary = File.createTempFile("gif-", ".mp4", context.getCacheDir());
            first = encode(movie, duration, size[0], size[1], temporary, deadline);
            long length = temporary.length();
            if (length <= 0 || length > 8L * 1024 * 1024) throw new Failure("The converted GIF is too large");
            byte[] bytes = new byte[(int) length];
            try (FileInputStream in = new FileInputStream(temporary)) {
                int done = 0;
                while (done < bytes.length) {
                    int n = in.read(bytes, done, bytes.length - done);
                    if (n < 0) throw new IOException();
                    done += n;
                }
            }
            Result result = new Result(bytes, size[0], size[1], jpeg(first), first);
            first = null;
            return result;
        } catch (Failure failure) {
            throw failure;
        } catch (IOException | RuntimeException failed) {
            throw new Failure("Could not convert this GIF");
        } finally {
            if (first != null) first.recycle();
            if (temporary != null) temporary.delete();
        }
    }

    private static Bitmap encode(Movie movie, int duration, int width, int height, File out, long deadline) throws IOException {
        MediaFormat format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height);
        format.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
        format.setInteger(MediaFormat.KEY_BIT_RATE, BITRATE);
        format.setInteger(MediaFormat.KEY_FRAME_RATE, FPS);
        format.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1);
        MediaCodec codec = null;
        Surface surface = null;
        GifEncoderSurface frames = null;
        MediaMuxer muxer = null;
        boolean started = false;
        Bitmap frame = null, first = null;
        try {
            codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC);
            codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
            surface = codec.createInputSurface();
            codec.start();
            muxer = new MediaMuxer(out.getAbsolutePath(), MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4);
            frame = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
            Canvas source = new Canvas(frame);
            source.scale((float) width / movie.width(), (float) height / movie.height());
            MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
            int[] track = {-1};
            int[] written = {0};
            frames = GifEncoderSurface.open(surface, frame);
            int total = frameCount(duration);
            for (int i = 0; i < total; i++) {
                if (System.nanoTime() > deadline) throw new Failure("Converting the GIF took too long");
                source.drawColor(Color.WHITE); // MP4 has no alpha; transparent GIF pixels become white.
                movie.setTime(movieTimeMs(i, duration));
                movie.draw(source, 0, 0);
                // createScaledBitmap can return the input itself at the same size. We
                // need a snapshot before the next draw, independent of frame.recycle().
                if (i == 0) {
                    first = frame.copy(Bitmap.Config.ARGB_8888, false);
                    if (first == null) throw new IOException();
                }
                frames.post(frame, sampleTimeUs(i, duration));
                started = drain(codec, muxer, info, track, written, duration, started, false, deadline);
            }
            codec.signalEndOfInputStream();
            started = drain(codec, muxer, info, track, written, duration, started, true, deadline);
            if (!started || written[0] != total) throw new Failure("Could not convert every GIF frame");
            // The final frame may last only part of a sampling interval.
            // Give MediaMuxer the exact end of the source loop.
            info.set(0, 0, endTimeUs(duration), MediaCodec.BUFFER_FLAG_END_OF_STREAM);
            muxer.writeSampleData(track[0], ByteBuffer.allocateDirect(1), info);
            muxer.stop();
            started = false;
            Bitmap snapshot = first;
            first = null;
            return snapshot;
        } finally {
            if (frames != null) frames.close();
            if (frame != null) frame.recycle();
            if (first != null) first.recycle();
            if (codec != null) {
                try { codec.stop(); } catch (RuntimeException ignored) { }
                codec.release();
            }
            if (surface != null) surface.release();
            if (muxer != null) {
                try { if (started) muxer.stop(); } catch (RuntimeException ignored) { }
                muxer.release();
            }
        }
    }

    /** Drain encoded samples in source order, waiting for EOS only after the last input. */
    private static boolean drain(MediaCodec codec, MediaMuxer muxer, MediaCodec.BufferInfo info, int[] track,
                                 int[] written, int duration, boolean started, boolean last, long deadline) throws IOException {
        while (true) {
            if (System.nanoTime() > deadline) throw new Failure("Converting the GIF took too long");
            int index = codec.dequeueOutputBuffer(info, last ? 20_000 : 0);
            if (index == MediaCodec.INFO_TRY_AGAIN_LATER) {
                if (!last) return started;
                continue;
            }
            if (index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                if (started) throw new IOException();
                track[0] = muxer.addTrack(codec.getOutputFormat());
                muxer.start();
                started = true;
                continue;
            }
            if (index < 0) continue;
            ByteBuffer data = codec.getOutputBuffer(index);
            boolean config = (info.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0;
            boolean end = (info.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0;
            if (!config && info.size > 0 && data != null) {
                if (!started) throw new IOException();
                data.position(info.offset);
                data.limit(info.offset + info.size);
                if (written[0] >= frameCount(duration)) throw new Failure("Unexpected GIF frame timing");
                info.presentationTimeUs = sampleTimeUs(written[0]++, duration);
                info.flags &= ~MediaCodec.BUFFER_FLAG_END_OF_STREAM;
                muxer.writeSampleData(track[0], data, info);
            }
            codec.releaseOutputBuffer(index, false);
            if (end) return started;
        }
    }

    /** Shared with photos and picked videos. The JNI upload limit is 32 KiB. */
    static byte[] jpeg(Bitmap frame) { return jpeg(frame, 160f); }

    /** The still of a video, which receivers show at the width of a bubble until it is played. */
    static byte[] still(Bitmap frame) {
        byte[] large = jpeg(frame, 320f);
        return large.length > 0 ? large : jpeg(frame);
    }

    private static byte[] jpeg(Bitmap frame, float edge) {
        float factor = Math.min(1f, edge / Math.max(frame.getWidth(), frame.getHeight()));
        Bitmap small = Bitmap.createScaledBitmap(frame, Math.max(1, Math.round(frame.getWidth() * factor)),
                Math.max(1, Math.round(frame.getHeight() * factor)), true);
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        try {
            if (!small.compress(Bitmap.CompressFormat.JPEG, 65, out) || out.size() > 32768) return new byte[0];
            return out.toByteArray();
        } finally { if (small != frame) small.recycle(); }
    }
}
