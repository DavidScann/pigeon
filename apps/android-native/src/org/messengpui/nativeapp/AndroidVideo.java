package org.messengpui.nativeapp;

import android.graphics.Bitmap;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaExtractor;
import android.media.MediaFormat;
import android.media.MediaMetadataRetriever;
import android.media.MediaMuxer;
import android.os.Build;
import android.view.Surface;
import java.io.File;
import java.io.IOException;
import java.nio.ByteBuffer;

/**
 * The phone's own readers, codecs and writer for one source, as {@link VideoCodecs}. No call waits for a codec: a
 * buffer that is not there yet is nothing, and the caller comes back.
 *
 * <p>Implementation choices: AVC with a key frame every two seconds, AAC LC, and the lower of the two codec
 * priorities, which gives way to what is on screen, at the fastest rate the codec has.
 */
final class AndroidVideo implements VideoCodecs {
    private static final int BACKGROUND = 1;
    /** Asks the codecs for as many pictures a second as they manage, not for the speed the video plays at. */
    private static final int FAST = Short.MAX_VALUE;

    private final VideoInput input;

    AndroidVideo(VideoInput input) { this.input = input; }

    // ---- reading ------------------------------------------------------------------------------------

    @Override public VideoRules.Facts facts() throws IOException {
        MediaExtractor extractor = new MediaExtractor();
        MediaMetadataRetriever meta = new MediaMetadataRetriever();
        try {
            extractor.setDataSource(input.source());
            meta.setDataSource(input.source());
            return describe(extractor, meta, input.length());
        } finally {
            extractor.release();
            release(meta);
        }
    }

    @Override public VideoRules.Facts check(File made) throws IOException {
        MediaExtractor extractor = new MediaExtractor();
        MediaMetadataRetriever meta = new MediaMetadataRetriever();
        try {
            extractor.setDataSource(made.getAbsolutePath());
            meta.setDataSource(made.getAbsolutePath());
            return describe(extractor, meta, made.length());
        } finally {
            extractor.release();
            release(meta);
        }
    }

    @Override public boolean alike(File made, VideoRules.Facts source) throws IOException {
        MediaMetadataRetriever before = new MediaMetadataRetriever(), after = new MediaMetadataRetriever();
        try {
            before.setDataSource(input.source());
            after.setDataSource(made.getAbsolutePath());
            for (int third = 1; third <= 2; third++) {
                long at = source.durationUs * third / 3;
                int[] first = small(before, at);
                // What Android cannot draw of the source says nothing about the result.
                if (first != null && !VideoRules.alike(first, small(after, at), source.hdr)) return false;
            }
            return true;
        } finally {
            release(before);
            release(after);
        }
    }

    /** A small first picture, or null. */
    Bitmap preview() {
        MediaMetadataRetriever meta = new MediaMetadataRetriever();
        try {
            meta.setDataSource(input.source());
            return frame(meta, 0, MediaMetadataRetriever.OPTION_CLOSEST_SYNC, 192);
        } catch (RuntimeException | OutOfMemoryError undrawn) {
            return null;
        } finally {
            release(meta);
        }
    }

    /** The picture at a time, no larger than {@code edge} where Android can make it small itself: from 8.1 on. */
    private static Bitmap frame(MediaMetadataRetriever meta, long atUs, int option, int edge) {
        return android.os.Build.VERSION.SDK_INT >= 27 ? meta.getScaledFrameAtTime(atUs, option, edge, edge)
                : meta.getFrameAtTime(atUs, option);
    }

    /** The picture at a time as few, plain pixels, or null. */
    private static int[] small(MediaMetadataRetriever meta, long atUs) {
        Bitmap frame = frame(meta, atUs, MediaMetadataRetriever.OPTION_CLOSEST, 96);
        if (frame == null) return null;
        Bitmap few = Bitmap.createScaledBitmap(frame, 16, 16, true);
        int[] pixels = new int[16 * 16];
        few.getPixels(pixels, 0, 16, 0, 0, 16, 16);
        few.recycle();
        frame.recycle();
        return pixels;
    }

    private static void release(MediaMetadataRetriever meta) {
        try { meta.release(); }
        catch (Exception ignored) { /* Android 10 and later declare it. */ }
    }

    private static VideoRules.Facts describe(MediaExtractor extractor, MediaMetadataRetriever meta, long bytes) {
        VideoRules.Facts facts = new VideoRules.Facts();
        facts.bytes = bytes;
        facts.durationUs = number(meta, MediaMetadataRetriever.METADATA_KEY_DURATION) * 1000;
        facts.rotation = (int) number(meta, MediaMetadataRetriever.METADATA_KEY_VIDEO_ROTATION);
        boolean hdr = Build.VERSION.SDK_INT >= 30
                && highRange((int) number(meta, MediaMetadataRetriever.METADATA_KEY_COLOR_TRANSFER));
        for (int i = 0; i < extractor.getTrackCount(); i++) {
            MediaFormat format = extractor.getTrackFormat(i);
            String mime = format.getString(MediaFormat.KEY_MIME);
            if (mime == null) continue;
            if (facts.video == null && mime.startsWith("video/")) {
                facts.video = mime;
                facts.width = value(format, MediaFormat.KEY_WIDTH);
                facts.height = value(format, MediaFormat.KEY_HEIGHT);
                facts.fps = rate(format);
                facts.videoBps = value(format, MediaFormat.KEY_BIT_RATE);
                facts.videoUs = length(format);
                hdr |= highRange(value(format, MediaFormat.KEY_COLOR_TRANSFER))
                        || "video/dolby-vision".equals(mime);
            } else if (facts.audio == null && mime.startsWith("audio/")) {
                facts.audio = mime;
                facts.channels = value(format, MediaFormat.KEY_CHANNEL_COUNT);
                facts.audioBps = value(format, MediaFormat.KEY_BIT_RATE);
                facts.audioUs = length(format);
            }
        }
        facts.hdr = hdr;
        if (facts.durationUs <= 0) facts.durationUs = Math.max(facts.videoUs, facts.audioUs);
        if (facts.videoBps <= 0 && facts.durationUs > 0)
            facts.videoBps = (int) Math.min(Integer.MAX_VALUE,
                    Math.max(0, bytes * 8_000_000 / facts.durationUs - facts.audioBps));
        return facts;
    }

    private static long number(MediaMetadataRetriever meta, int key) {
        try {
            String value = meta.extractMetadata(key);
            return value == null ? 0 : Long.parseLong(value);
        } catch (NumberFormatException odd) { return 0; }
    }

    private static boolean highRange(int transfer) {
        return transfer == MediaFormat.COLOR_TRANSFER_ST2084 || transfer == MediaFormat.COLOR_TRANSFER_HLG;
    }

    private static int value(MediaFormat format, String key) {
        try { return format.containsKey(key) ? format.getInteger(key) : 0; }
        catch (ClassCastException otherKind) { return 0; }
    }

    /** A container states it as a whole or a broken number. */
    private static float rate(MediaFormat format) {
        if (!format.containsKey(MediaFormat.KEY_FRAME_RATE)) return 0;
        try { return format.getInteger(MediaFormat.KEY_FRAME_RATE); }
        catch (ClassCastException broken) {
            try { return format.getFloat(MediaFormat.KEY_FRAME_RATE); }
            catch (ClassCastException neither) { return 0; }
        }
    }

    private static long length(MediaFormat format) {
        try { return format.containsKey(MediaFormat.KEY_DURATION) ? format.getLong(MediaFormat.KEY_DURATION) : 0; }
        catch (ClassCastException otherKind) { return 0; }
    }

    @Override public Track track(boolean video) throws IOException {
        MediaExtractor extractor = new MediaExtractor();
        boolean handedOn = false;
        try {
            extractor.setDataSource(input.source());
            String wanted = video ? "video/" : "audio/";
            for (int i = 0; i < extractor.getTrackCount(); i++) {
                MediaFormat format = extractor.getTrackFormat(i);
                String mime = format.getString(MediaFormat.KEY_MIME);
                if (mime == null || !mime.startsWith(wanted)) continue;
                extractor.selectTrack(i);
                Reader reader = new Reader(extractor, format, video);
                handedOn = true;
                return reader;
            }
            return null;
        } finally {
            if (!handedOn) extractor.release();
        }
    }

    private static final class Reader implements Track {
        private final MediaExtractor extractor;
        private final MediaFormat format;
        private final long first, duration;
        private final int largest;

        Reader(MediaExtractor extractor, MediaFormat format, boolean video) {
            this.extractor = extractor;
            this.format = format;
            first = Math.max(0, extractor.getSampleTime());
            duration = length(format);
            long pixels = (long) value(format, MediaFormat.KEY_WIDTH) * value(format, MediaFormat.KEY_HEIGHT);
            largest = (int) Math.min(32L << 20, Math.max(video ? Math.max(2L << 20, pixels * 3 / 2) : 256L << 10,
                    value(format, MediaFormat.KEY_MAX_INPUT_SIZE)));
        }

        @Override public Object format() { return format; }
        @Override public long firstUs() { return first; }
        @Override public long durationUs() { return duration; }
        @Override public int largest() { return largest; }

        @Override public boolean read(ByteBuffer into, Packet packet) {
            int size = extractor.readSampleData(into, 0);
            if (size < 0) return false;
            packet.set(0, size, extractor.getSampleTime(),
                    (extractor.getSampleFlags() & MediaExtractor.SAMPLE_FLAG_SYNC) != 0, false, false);
            extractor.advance();
            return true;
        }

        @Override public void close() { extractor.release(); }
    }

    // ---- codecs -------------------------------------------------------------------------------------

    @Override public int[] size(int width, int height) throws IOException {
        MediaCodec probe = MediaCodec.createEncoderByType(VideoRules.AVC);
        try {
            MediaCodecInfo.VideoCapabilities takes =
                    probe.getCodecInfo().getCapabilitiesForType(VideoRules.AVC).getVideoCapabilities();
            int across = Math.max(2, takes.getWidthAlignment()), down = Math.max(2, takes.getHeightAlignment());
            return new int[] {Math.max(across, width / across * across), Math.max(down, height / down * down)};
        } finally {
            probe.release();
        }
    }

    @Override public Codec videoEncoder(int width, int height, int bitsPerSecond, int fps) throws IOException {
        MediaFormat format = MediaFormat.createVideoFormat(VideoRules.AVC, width, height);
        format.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
        format.setInteger(MediaFormat.KEY_BIT_RATE, bitsPerSecond);
        format.setInteger(MediaFormat.KEY_FRAME_RATE, fps);
        format.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 2);
        format.setInteger(MediaFormat.KEY_PRIORITY, BACKGROUND);
        format.setInteger(MediaFormat.KEY_OPERATING_RATE, FAST);
        try { return videoEncoder(format); }
        catch (RuntimeException refused) {
            // Some codecs take no rate they cannot reach.
            format.setInteger(MediaFormat.KEY_OPERATING_RATE, fps);
            return videoEncoder(format);
        }
    }

    private static Codec videoEncoder(MediaFormat format) throws IOException {
        Coder coder = new Coder(MediaCodec.createEncoderByType(VideoRules.AVC));
        boolean started = false;
        try {
            coder.codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
            coder.surface = coder.codec.createInputSurface();
            coder.codec.start();
            started = true;
            return coder;
        } finally {
            if (!started) coder.close();
        }
    }

    @Override public Screen screen(Codec encoder, int width, int height, double shrunk) throws IOException {
        return VideoScreen.open(((Coder) encoder).surface, width, height, shrunk);
    }

    @Override public Codec videoDecoder(Object source, Screen screen, boolean toneMap) throws IOException {
        MediaFormat format = (MediaFormat) source;
        // The turn is written into the file, so the pictures are left as they are coded.
        format.setInteger(MediaFormat.KEY_ROTATION, 0);
        format.setInteger(MediaFormat.KEY_PRIORITY, BACKGROUND);
        format.setInteger(MediaFormat.KEY_OPERATING_RATE, FAST);
        if (toneMap) {
            if (Build.VERSION.SDK_INT < 31) throw new VideoRules.Refused(VideoRules.NO_HDR);
            format.setInteger(MediaFormat.KEY_COLOR_TRANSFER_REQUEST, MediaFormat.COLOR_TRANSFER_SDR_VIDEO);
        }
        try { return videoDecoder(format, screen, toneMap); }
        catch (RuntimeException refused) {
            format.setInteger(MediaFormat.KEY_OPERATING_RATE, VideoRules.FPS);
            return videoDecoder(format, screen, toneMap);
        }
    }

    private static Codec videoDecoder(MediaFormat format, Screen screen, boolean toneMap) throws IOException {
        Coder coder = new Coder(MediaCodec.createDecoderByType(format.getString(MediaFormat.KEY_MIME)));
        coder.pictures = true;
        coder.toneMapped = toneMap;
        boolean started = false;
        try {
            coder.codec.configure(format, ((VideoScreen) screen).surface(), null, 0);
            // The codec says in its input format whether it will do this.
            if (toneMap && Build.VERSION.SDK_INT >= 31
                    && value(coder.codec.getInputFormat(), MediaFormat.KEY_COLOR_TRANSFER_REQUEST)
                            != MediaFormat.COLOR_TRANSFER_SDR_VIDEO)
                throw new VideoRules.Refused(VideoRules.NO_HDR);
            coder.codec.start();
            started = true;
            return coder;
        } finally {
            if (!started) coder.close();
        }
    }

    @Override public Codec audioDecoder(Object source) throws IOException {
        MediaFormat format = (MediaFormat) source;
        Coder coder = new Coder(MediaCodec.createDecoderByType(format.getString(MediaFormat.KEY_MIME)));
        boolean started = false;
        try {
            coder.codec.configure(format, null, null, 0);
            coder.codec.start();
            started = true;
            return coder;
        } finally {
            if (!started) coder.close();
        }
    }

    @Override public int[] pcm(Object source) throws IOException {
        MediaFormat format = (MediaFormat) source;
        // 2 is AudioFormat.ENCODING_PCM_16BIT, which a decoder puts out unless it says otherwise.
        if (format.containsKey(MediaFormat.KEY_PCM_ENCODING) && format.getInteger(MediaFormat.KEY_PCM_ENCODING) != 2)
            throw new IOException("Unknown sound");
        return new int[] {value(format, MediaFormat.KEY_SAMPLE_RATE), value(format, MediaFormat.KEY_CHANNEL_COUNT)};
    }

    @Override public Codec audioEncoder(int rate, int channels, int bitsPerSecond) throws IOException {
        MediaFormat format = MediaFormat.createAudioFormat(VideoRules.AAC, rate, channels);
        format.setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC);
        format.setInteger(MediaFormat.KEY_BIT_RATE, bitsPerSecond);
        format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 16 * 1024);
        Coder coder = new Coder(MediaCodec.createEncoderByType(VideoRules.AAC));
        boolean started = false;
        try {
            coder.codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
            coder.codec.start();
            started = true;
            return coder;
        } finally {
            if (!started) coder.close();
        }
    }

    private static final class Coder implements Codec {
        final MediaCodec codec;
        /** An encoder's input. */
        Surface surface;
        /** A video decoder, and whether it was asked for normal colour. */
        boolean pictures, toneMapped;
        private final MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
        private int filling = -1;

        Coder(MediaCodec codec) { this.codec = codec; }

        @Override public ByteBuffer input() {
            if (filling < 0) filling = codec.dequeueInputBuffer(0);
            return filling < 0 ? null : codec.getInputBuffer(filling);
        }

        @Override public void queue(int size, long timeUs, boolean end) {
            codec.queueInputBuffer(filling, 0, size, timeUs, end ? MediaCodec.BUFFER_FLAG_END_OF_STREAM : 0);
            filling = -1;
        }

        @Override public void end() { codec.signalEndOfInputStream(); }

        @Override public int output(Packet packet) throws IOException {
            int index = codec.dequeueOutputBuffer(info, 0);
            if (index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                if (pictures && highRange(value(codec.getOutputFormat(), MediaFormat.KEY_COLOR_TRANSFER))) {
                    if (toneMapped) throw new VideoRules.Refused(VideoRules.NO_HDR);
                    throw new VideoRules.Hdr();
                }
                return FORMAT;
            }
            if (index < 0) return NOTHING;
            packet.set(info.offset, info.size, info.presentationTimeUs,
                    (info.flags & MediaCodec.BUFFER_FLAG_KEY_FRAME) != 0,
                    (info.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0,
                    (info.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0);
            return index;
        }

        @Override public ByteBuffer buffer(int index) { return codec.getOutputBuffer(index); }

        @Override public Object format() { return codec.getOutputFormat(); }

        @Override public void release(int index, boolean render) { codec.releaseOutputBuffer(index, render); }

        @Override public void close() {
            try { codec.stop(); }
            catch (RuntimeException broken) { /* Released all the same. */ }
            codec.release();
            if (surface != null) surface.release();
            surface = null;
        }
    }

    // ---- writing ------------------------------------------------------------------------------------

    @Override public Muxer muxer(File out, int rotation) throws IOException {
        MediaMuxer muxer = new MediaMuxer(out.getAbsolutePath(), MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4);
        boolean opened = false;
        try {
            int turn = (rotation % 360 + 360) % 360;
            if (turn % 90 == 0 && turn != 0) muxer.setOrientationHint(turn);
            opened = true;
        } finally {
            if (!opened) muxer.release();
        }
        return new Writer(muxer);
    }

    private static final class Writer implements Muxer {
        private final MediaMuxer muxer;
        private final MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
        private boolean started;

        Writer(MediaMuxer muxer) { this.muxer = muxer; }

        @Override public int add(Object format) { return muxer.addTrack((MediaFormat) format); }

        @Override public void start() {
            muxer.start();
            started = true;
        }

        @Override public void write(int track, ByteBuffer data, Packet packet) {
            info.set(packet.offset, packet.size, packet.timeUs,
                    (packet.key ? MediaCodec.BUFFER_FLAG_KEY_FRAME : 0)
                    | (packet.end ? MediaCodec.BUFFER_FLAG_END_OF_STREAM : 0));
            muxer.writeSampleData(track, data, info);
        }

        @Override public void finish() {
            muxer.stop();
            started = false;
        }

        @Override public void close() {
            if (started) {
                try { muxer.stop(); }
                catch (RuntimeException unfinished) { /* The file is thrown away. */ }
                started = false;
            }
            muxer.release();
        }
    }
}
