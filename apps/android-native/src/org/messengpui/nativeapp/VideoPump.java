package org.messengpui.nativeapp;

import java.io.Closeable;
import java.io.File;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.List;
import java.util.function.BooleanSupplier;

/**
 * One attempt: moves a video through readers, codecs and the writer into one MP4, on the calling thread. Pictures
 * go from the decoder to the encoder through a {@link VideoCodecs.Screen} and are never held here; sound is handed
 * from buffer to buffer. Nothing is allocated for a frame, so what it uses does not grow with the length.
 * No Android types, host-tested.
 */
final class VideoPump {
    /** Told as something comes out, with how far the picture is, 0 to 1000. */
    interface Beat { void beat(int permille); }

    /** The result is, or is going to be, larger than it may be. */
    static final class Over extends IOException {
        private static final long serialVersionUID = 1L;
        /** The size it was heading for, as a multiple of what it may be. */
        final double times;
        Over(double times) { this.times = Math.max(1, times); }
    }

    /** How much of the length, in thousandths, is written before a size is foretold, and by how much it must be over. */
    private static final int FORETELL = 250;
    private static final double CLEARLY = 1.15;

    static final class Stopped extends IOException { private static final long serialVersionUID = 1L; }

    /** What went into the file. */
    static final class Made {
        int width, height;
        long frames, sounds, bytes;
    }

    /** How far the sound may run ahead of the picture, so that the writer keeps them side by side. */
    private static final long AHEAD_US = 1_000_000;

    private final List<Closeable> open = new ArrayList<>();
    private final VideoCodecs codecs;
    private final Beat beat;
    private final long most, baseUs, lengthUs;
    private final Made made = new Made();
    /** For the entry that only says how long the last sample is. */
    private final ByteBuffer empty = ByteBuffer.allocateDirect(1);
    private VideoCodecs.Muxer muxer;
    /** Not for streams that are only moved, whose size is known. */
    private boolean foretells;
    private boolean started;
    private long videoAtUs, audioAtUs;

    private VideoPump(VideoCodecs codecs, Beat beat, long most, long baseUs, long lengthUs) {
        this.codecs = codecs;
        this.beat = beat;
        this.most = most;
        this.baseUs = baseUs;
        this.lengthUs = Math.max(1, lengthUs);
    }

    /**
     * Writes {@code out} as {@code attempt} says. Everything it opens is closed when this returns or throws.
     *
     * @param most the largest the media may add up to
     * @param stop asked between steps
     */
    static Made run(VideoCodecs codecs, VideoRules.Facts facts, VideoRules.Attempt attempt, File out, long most,
            BooleanSupplier stop, Beat beat) throws IOException {
        List<Closeable> tracks = new ArrayList<>(2);
        VideoPump pump = null;
        try {
            VideoCodecs.Track picture = codecs.track(true);
            if (picture == null) throw new IOException("No picture");
            tracks.add(picture);
            VideoCodecs.Track sound = codecs.track(false);
            if (sound != null) tracks.add(sound);
            if ((sound == null) != (facts.audio == null)) throw new IOException("Sound missing");
            long base = sound == null ? picture.firstUs() : Math.min(picture.firstUs(), sound.firstUs());
            pump = new VideoPump(codecs, beat, most, Math.max(0, base), facts.durationUs);
            return pump.go(picture, sound, facts, attempt, out, stop);
        } finally {
            if (pump != null) close(pump.open);
            close(tracks);
        }
    }

    /** The last opened goes first. One that fails to close does not keep the others open. */
    private static void close(List<Closeable> open) {
        for (int i = open.size() - 1; i >= 0; i--) {
            try { open.get(i).close(); }
            catch (IOException | RuntimeException broken) { /* The rest still close. */ }
        }
        open.clear();
    }

    private <T extends Closeable> T keep(T one) {
        open.add(one);
        return one;
    }

    private Made go(VideoCodecs.Track picture, VideoCodecs.Track sound, VideoRules.Facts facts,
            VideoRules.Attempt attempt, File out, BooleanSupplier stop) throws IOException {
        muxer = keep(codecs.muxer(out, facts.rotation));
        Lane video;
        if (attempt.repack) {
            made.width = facts.width;
            made.height = facts.height;
            video = new Copy(picture, true);
        } else {
            int[] size = codecs.size(attempt.width, attempt.height);
            made.width = size[0];
            made.height = size[1];
            foretells = true;
            VideoCodecs.Codec encoder = keep(codecs.videoEncoder(size[0], size[1], attempt.videoBps, attempt.fps));
            VideoCodecs.Screen screen = keep(codecs.screen(encoder, size[0], size[1],
                    (double) facts.width / size[0]));
            VideoCodecs.Codec decoder = keep(codecs.videoDecoder(picture.format(), screen, attempt.toneMap));
            video = new Picture(picture, decoder, screen, encoder, attempt.fps);
        }
        Lane audio = null;
        if (sound != null) {
            audio = attempt.repack || attempt.audioBps == 0 ? new Copy(sound, false)
                    : new Sound(sound, keep(codecs.audioDecoder(sound.format())), attempt.audioBps);
        }
        while (!video.done || audio != null && !audio.done) {
            if (stop.getAsBoolean()) throw new Stopped();
            boolean moved = video.step();
            // Before the writer starts, the sound is what it waits for.
            if (audio != null && (!started || video.done || audioAtUs <= videoAtUs + AHEAD_US)) moved |= audio.step();
            if (!started && video.format != null && (audio == null || audio.format != null)) {
                video.track = muxer.add(video.format);
                if (audio != null) audio.track = muxer.add(audio.format);
                muxer.start();
                started = true;
                moved = true;
            }
            if (!moved) pause();
        }
        if (made.frames == 0 || sound != null && made.sounds == 0) throw new IOException("Nothing came out");
        muxer.finish();
        return made;
    }

    private static void pause() throws Stopped {
        try { Thread.sleep(2); }
        catch (InterruptedException stopped) { throw new Stopped(); }
    }

    private void moved() {
        beat.beat((int) Math.max(0, Math.min(1000, videoAtUs * 1000 / lengthUs)));
    }

    /** What the file will weigh if it goes on as it did, as a multiple of what it may. */
    private double heading() {
        return videoAtUs <= 0 ? 1 : (double) made.bytes / most * lengthUs / videoAtUs;
    }

    private long time(long sourceUs) { return Math.max(0, sourceUs - baseUs); }

    /** One stream on its way into the file. */
    private abstract class Lane {
        final boolean video;
        /** What the writer is told, once known. */
        Object format;
        int track;
        boolean done;
        final VideoCodecs.Packet packet = new VideoCodecs.Packet();
        private long writtenUs = -1;

        Lane(boolean video) { this.video = video; }

        abstract boolean step() throws IOException;

        final void write(ByteBuffer data, VideoCodecs.Packet sample) throws IOException {
            // Sound is in the order it is heard; pictures may be stored out of the order they are shown.
            if (!video && sample.timeUs <= writtenUs) sample.timeUs = writtenUs + 1;
            made.bytes += sample.size;
            if (made.bytes > most) throw new Over(heading());
            if (foretells && videoAtUs * 1000 / lengthUs >= FORETELL && heading() > CLEARLY) throw new Over(heading());
            muxer.write(track, data, sample);
            if (sample.timeUs > writtenUs) writtenUs = sample.timeUs;
            if (video) {
                made.frames++;
                videoAtUs = writtenUs;
            } else {
                made.sounds++;
                audioAtUs = writtenUs;
            }
            moved();
        }

        /** Ends the track, saying how long its last sample is. */
        final void finish(long endUs) throws IOException {
            if (endUs > writtenUs && writtenUs >= 0) {
                packet.set(0, 0, endUs, false, false, true);
                muxer.write(track, empty, packet);
            }
            done = true;
        }
    }

    /** A stream moved as it is. */
    private final class Copy extends Lane {
        private final VideoCodecs.Track source;
        private final ByteBuffer data;

        Copy(VideoCodecs.Track source, boolean video) {
            super(video);
            this.source = source;
            format = source.format();
            data = ByteBuffer.allocateDirect(source.largest());
        }

        @Override boolean step() throws IOException {
            if (!started || done) return false;
            data.clear();
            if (source.read(data, packet)) {
                packet.timeUs = time(packet.timeUs);
                write(data, packet);
            } else finish(time(source.firstUs() + source.durationUs()));
            return true;
        }
    }

    /** A decoder and what feeds it. */
    private abstract class Recoded extends Lane {
        final VideoCodecs.Track source;
        final VideoCodecs.Codec decoder;
        VideoCodecs.Codec encoder;
        final VideoCodecs.Packet decoded = new VideoCodecs.Packet();
        private final VideoCodecs.Packet read = new VideoCodecs.Packet();
        /** Read by whoever feeds it. */
        boolean fed;

        Recoded(boolean video, VideoCodecs.Track source, VideoCodecs.Codec decoder) {
            super(video);
            this.source = source;
            this.decoder = decoder;
        }

        final boolean feed() throws IOException {
            if (fed) return false;
            ByteBuffer input = decoder.input();
            if (input == null) return false;
            input.clear();
            if (source.read(input, read)) decoder.queue(read.size, read.timeUs, false);
            else {
                decoder.queue(0, 0, true);
                fed = true;
            }
            return true;
        }

        /** Takes what the encoder has made and writes it. */
        final boolean drain() throws IOException {
            if (encoder == null || done) return false;
            // What follows the format is media, which the writer takes only once it has started.
            if (format != null && !started) return false;
            int index = encoder.output(packet);
            if (index == VideoCodecs.Codec.NOTHING) return false;
            if (index == VideoCodecs.Codec.FORMAT) {
                if (format != null) throw new IOException("Format changed");
                format = encoder.format();
                return true;
            }
            boolean end = packet.end;
            if (packet.size > 0 && !packet.config) {
                if (format == null || !started) throw new IOException("Media before its format");
                packet.end = false;
                write(encoder.buffer(index), packet);
            }
            if (end) {
                if (!started) throw new IOException("Ended before it began");
                finish(time(source.firstUs() + source.durationUs()));
            }
            encoder.release(index, false);
            return true;
        }
    }

    /**
     * Reads the pictures and hands them to the decoder beside the thread that draws and writes, which would else
     * wait for every read. It alone touches their track and the decoder's input. Closed before either.
     */
    private static final class Feeder implements Closeable {
        private final Recoded lane;
        private volatile boolean stop;
        private volatile Throwable failure;
        private final Thread thread = new Thread(this::run, "video-feed");

        Feeder(Recoded lane) { this.lane = lane; }

        private void run() {
            try {
                while (!stop && !lane.fed) if (!lane.feed()) pause();
            } catch (IOException | RuntimeException | Error failed) { failure = failed; }
        }

        /** Its failure is the attempt's. */
        void check() throws IOException {
            Throwable failed = failure;
            if (failed == null) return;
            if (failed instanceof IOException) throw (IOException) failed;
            if (failed instanceof Error) throw (Error) failed;
            throw (RuntimeException) failed;
        }

        @Override public void close() {
            stop = true;
            boolean interrupted = false;
            while (thread.isAlive()) {
                try { thread.join(); }
                catch (InterruptedException again) { interrupted = true; }
            }
            if (interrupted) Thread.currentThread().interrupt();
        }
    }

    private final class Picture extends Recoded {
        private final Feeder feeder = keep(new Feeder(this));
        private final VideoCodecs.Screen screen;
        private final VideoRules.Pace pace;
        private boolean waiting, decodedAll, told;
        private long pendingUs;

        Picture(VideoCodecs.Track source, VideoCodecs.Codec decoder, VideoCodecs.Screen screen,
                VideoCodecs.Codec encoder, int fps) {
            super(true, source, decoder);
            this.screen = screen;
            this.encoder = encoder;
            pace = new VideoRules.Pace(fps);
            feeder.thread.start();
        }

        @Override boolean step() throws IOException {
            feeder.check();
            boolean moved = false;
            if (waiting) {
                if (screen.arrived()) {
                    screen.draw(pendingUs);
                    waiting = false;
                    moved = true;
                }
            } else if (!decodedAll && (format == null || started)) {
                // An encoder that nothing is taken from fills up, so no more is drawn until the writer starts.
                int index = decoder.output(decoded);
                if (index == VideoCodecs.Codec.FORMAT) moved = true;
                else if (index != VideoCodecs.Codec.NOTHING) {
                    boolean show = decoded.size > 0 && pace.keep(decoded.timeUs);
                    decodedAll = decoded.end;
                    decoder.release(index, show);
                    if (show) {
                        waiting = true;
                        pendingUs = time(decoded.timeUs);
                    }
                    moved();
                    moved = true;
                }
            }
            if (decodedAll && !waiting && !told) {
                encoder.end();
                told = true;
                moved = true;
            }
            return drain() || moved;
        }
    }

    private final class Sound extends Recoded {
        private final int bitsPerSecond;
        private int rate, channels, held = -1;
        private ByteBuffer pcm;
        private long pcmUs, lastUs;
        private boolean pcmLast, decodedAll, told;

        Sound(VideoCodecs.Track source, VideoCodecs.Codec decoder, int bitsPerSecond) {
            super(false, source, decoder);
            this.bitsPerSecond = bitsPerSecond;
        }

        @Override boolean step() throws IOException {
            boolean moved = feed();
            if (held >= 0) moved |= give();
            else if (!decodedAll) moved |= take();
            if (decodedAll && held < 0 && !told) {
                if (encoder == null) throw new IOException("No sound decoded");
                ByteBuffer input = encoder.input();
                if (input != null) {
                    encoder.queue(0, lastUs, true);
                    told = true;
                    moved = true;
                }
            }
            return drain() || moved;
        }

        private boolean take() throws IOException {
            int index = decoder.output(decoded);
            if (index == VideoCodecs.Codec.NOTHING) return false;
            if (index == VideoCodecs.Codec.FORMAT) return true;
            if (decoded.size <= 0) {
                decodedAll = decoded.end;
                decoder.release(index, false);
                return true;
            }
            if (encoder == null) {
                // Only the decoder knows what it puts out, which may differ from what the file says.
                int[] form = codecs.pcm(decoder.format());
                rate = form[0];
                channels = form[1];
                if (rate <= 0 || channels <= 0) throw new IOException("Unknown sound");
                encoder = keep(codecs.audioEncoder(rate, channels, bitsPerSecond));
            }
            pcm = decoder.buffer(index);
            pcm.limit(decoded.offset + decoded.size);
            pcm.position(decoded.offset);
            pcmUs = time(decoded.timeUs);
            pcmLast = decoded.end;
            held = index;
            moved();
            return true;
        }

        /** Moves decoded sound into the encoder, as much as one of its buffers takes. */
        private boolean give() throws IOException {
            ByteBuffer input = encoder.input();
            if (input == null) return false;
            input.clear();
            int frame = 2 * channels;
            if (input.capacity() < frame) throw new IOException("No room for sound");
            // Whole samples only; an odd end is dropped.
            int size = Math.min(pcm.remaining(), input.capacity()) / frame * frame;
            if (size > 0) {
                int end = pcm.limit();
                pcm.limit(pcm.position() + size);
                input.put(pcm);
                pcm.limit(end);
                encoder.queue(size, pcmUs, false);
                lastUs = pcmUs;
                pcmUs += size / frame * 1_000_000L / rate;
            }
            if (pcm.remaining() < frame) {
                decoder.release(held, false);
                held = -1;
                pcm = null;
                decodedAll = pcmLast;
            }
            return true;
        }
    }
}
