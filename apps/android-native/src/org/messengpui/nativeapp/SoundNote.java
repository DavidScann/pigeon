package org.messengpui.nativeapp;

import android.content.Context;
import android.media.AudioFormat;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaExtractor;
import android.media.MediaFormat;
import android.media.MediaMuxer;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.ShortBuffer;

/**
 * A song for an encrypted chat. Such a chat plays only voice messages, so it is made one: AAC in MP4, with its
 * length and its bars. Worker only.
 */
final class SoundNote {
    /** Gives the extractor its file. */
    interface Source { void open(MediaExtractor into) throws IOException; }

    /** Bits in a second at best, and the least that is still worth hearing. */
    private static final int BEST = 128_000, LEAST = 48_000;
    /** How long nothing may happen. */
    private static final long PATIENCE_MS = 10_000;

    private SoundNote() {}

    /** Null when it cannot be read here or is too long; it then goes as a file. */
    static NativeSendFlow.File make(Context context, String name, Source source, LargeAttachment.Watch watch) {
        File to = null;
        try {
            to = File.createTempFile("sound-note-", ".m4a", context.getCacheDir());
            byte[] shape = convert(source, to, watch);
            if (shape == null || shape.length == 0 || to.length() > AttachmentInput.LIMIT) return null;
            byte[] bytes;
            try (InputStream in = new FileInputStream(to)) { bytes = AttachmentInput.read(in, to.length()); }
            int dot = name.lastIndexOf('.');
            return new NativeSendFlow.File((dot > 0 ? name.substring(0, dot) : name) + ".m4a", "audio/mp4", bytes, false, false,
                    true, 0, 0, shape);
        } catch (IOException | RuntimeException unreadable) {
            return null;
        } finally { if (to != null) to.delete(); }
    }

    /** So that the whole of it fits, or 0 when it would sound too poor. */
    static int rate(long micros) {
        if (micros <= 0) return BEST;
        long fits = (long) (AttachmentInput.LIMIT * 8L * 0.95 / (micros / 1e6));
        return fits < LEAST ? 0 : (int) Math.min(BEST, fits);
    }

    /** Writes the voice message, and returns what it states of its sound. Null when it cannot be made. */
    static byte[] convert(Source source, File to, LargeAttachment.Watch watch) throws IOException {
        MediaExtractor file = new MediaExtractor();
        MediaCodec decoder = null;
        Writer writer = null;
        try {
            source.open(file);
            MediaFormat format = null;
            for (int i = 0; i < file.getTrackCount() && format == null; i++) {
                MediaFormat track = file.getTrackFormat(i);
                String kind = track.getString(MediaFormat.KEY_MIME);
                if (kind == null || !kind.startsWith("audio/")) continue;
                file.selectTrack(i);
                format = track;
            }
            if (format == null) return null;
            int bits = rate(format.containsKey(MediaFormat.KEY_DURATION) ? format.getLong(MediaFormat.KEY_DURATION) : 0);
            if (bits == 0) return null;
            decoder = MediaCodec.createDecoderByType(format.getString(MediaFormat.KEY_MIME));
            decoder.configure(format, null, null, 0);
            decoder.start();
            MediaCodec.BufferInfo about = new MediaCodec.BufferInfo();
            boolean fed = false;
            long moved = System.currentTimeMillis();
            while (true) {
                if (watch != null && watch.cancelled()) return null;
                if (System.currentTimeMillis() - moved > PATIENCE_MS) return null;
                int in = fed ? -1 : decoder.dequeueInputBuffer(0);
                if (in >= 0) {
                    int size = file.readSampleData(decoder.getInputBuffer(in), 0);
                    fed = size < 0;
                    decoder.queueInputBuffer(in, 0, Math.max(0, size), fed ? 0 : file.getSampleTime(),
                            fed ? MediaCodec.BUFFER_FLAG_END_OF_STREAM : 0);
                    if (!fed) file.advance();
                    moved = System.currentTimeMillis();
                }
                int out = decoder.dequeueOutputBuffer(about, in >= 0 ? 0 : 5_000);
                if (out < 0) continue;
                moved = System.currentTimeMillis();
                ByteBuffer bytes = decoder.getOutputBuffer(out);
                if (bytes != null && about.size > 0) {
                    MediaFormat heard = decoder.getOutputFormat(out);
                    if (heard.containsKey(MediaFormat.KEY_PCM_ENCODING)
                            && heard.getInteger(MediaFormat.KEY_PCM_ENCODING) != AudioFormat.ENCODING_PCM_16BIT) return null;
                    int channels = heard.getInteger(MediaFormat.KEY_CHANNEL_COUNT), rate = heard.getInteger(MediaFormat.KEY_SAMPLE_RATE);
                    if (writer == null) writer = new Writer(to, channels, rate, bits);
                    else if (!writer.takes(channels, rate)) return null;
                    bytes.position(about.offset).limit(about.offset + about.size);
                    writer.add(bytes.order(ByteOrder.nativeOrder()).asShortBuffer());
                    // Where the file did not say how long it is.
                    if (to.length() > AttachmentInput.LIMIT) return null;
                }
                decoder.releaseOutputBuffer(out, false);
                if ((about.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) return writer == null ? null : writer.end();
            }
        } finally {
            if (decoder != null) decoder.release();
            if (writer != null) writer.close();
            file.release();
        }
    }

    /** Takes sound and writes the file. */
    private static final class Writer {
        private final int from, rate, channels, every;
        private final SoundShape shape;
        private final MediaCodec encoder;
        private final MediaMuxer muxer;
        private final MediaCodec.BufferInfo about = new MediaCodec.BufferInfo();
        private int track = -1;
        private long frames;
        /** Of a frame that is not whole yet. */
        private final int[] sums;
        private int summed;

        /** Encoders take no more than two channels and 48,000 frames in a second: more are brought together. */
        Writer(File to, int from, int rate, int bits) throws IOException {
            this.from = from;
            channels = from == 2 ? 2 : 1;
            sums = new int[channels];
            every = Math.max(1, (rate + 47_999) / 48_000);
            this.rate = rate / every;
            shape = new SoundShape(this.rate);
            MediaFormat format = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, this.rate, channels);
            format.setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC);
            format.setInteger(MediaFormat.KEY_BIT_RATE, channels == 1 ? Math.min(bits, 96_000) : bits);
            encoder = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_AAC);
            MediaMuxer made = null;
            try {
                encoder.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
                encoder.start();
                made = new MediaMuxer(to.getPath(), MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4);
            } finally { if (made == null) encoder.release(); }
            muxer = made;
        }

        boolean takes(int channels, int rate) { return channels == from && rate / every == this.rate; }

        void add(ShortBuffer sound) throws IOException {
            while (sound.remaining() >= from) {
                // Not enough for one more frame of ours. An encoder given nothing may take it for the end.
                if (sound.remaining() / from < every - summed) {
                    while (sound.remaining() >= from) { sum(sound); summed++; }
                    return;
                }
                int in = room();
                ByteBuffer buffer = encoder.getInputBuffer(in);
                buffer.clear();
                ShortBuffer into = buffer.order(ByteOrder.nativeOrder()).asShortBuffer();
                int put = 0;
                while (sound.remaining() >= from && into.remaining() >= channels) {
                    sum(sound);
                    if (++summed < every) continue;
                    shape.add(sums[0] / every);
                    for (int i = 0; i < channels; i++) { into.put((short) (sums[i] / every)); sums[i] = 0; }
                    summed = 0;
                    put++;
                }
                encoder.queueInputBuffer(in, 0, put * channels * 2, frames * 1_000_000 / rate, 0);
                frames += put;
                drain(0);
            }
        }

        private void sum(ShortBuffer sound) {
            if (channels == 2) { sums[0] += sound.get(); sums[1] += sound.get(); }
            else { int all = 0; for (int i = 0; i < from; i++) all += sound.get(); sums[0] += all / from; }
        }

        private int room() throws IOException {
            long began = System.currentTimeMillis();
            while (true) {
                int in = encoder.dequeueInputBuffer(5_000);
                if (in >= 0) return in;
                drain(0);
                if (System.currentTimeMillis() - began > PATIENCE_MS) throw new IOException("Stuck");
            }
        }

        /** True once the end was written. */
        private boolean drain(long wait) {
            while (true) {
                int out = encoder.dequeueOutputBuffer(about, wait);
                if (out == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                    track = muxer.addTrack(encoder.getOutputFormat());
                    muxer.start();
                    continue;
                }
                if (out == MediaCodec.INFO_TRY_AGAIN_LATER) return false;
                if (out < 0) continue;
                if (about.size > 0 && track >= 0 && (about.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0)
                    muxer.writeSampleData(track, encoder.getOutputBuffer(out), about);
                encoder.releaseOutputBuffer(out, false);
                if ((about.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) return true;
            }
        }

        /** Finishes the file, and says what it sounds like. */
        byte[] end() throws IOException {
            encoder.queueInputBuffer(room(), 0, 0, frames * 1_000_000 / rate, MediaCodec.BUFFER_FLAG_END_OF_STREAM);
            long began = System.currentTimeMillis();
            while (!drain(5_000)) if (System.currentTimeMillis() - began > PATIENCE_MS) throw new IOException("Stuck");
            if (track < 0) return null;
            muxer.stop();
            return shape.stated(rate);
        }

        void close() {
            encoder.release();
            try { muxer.release(); } catch (RuntimeException unfinished) { /* Its file is thrown away. */ }
        }
    }
}
