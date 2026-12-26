package org.messengpui.nativeapp;

import java.io.File;
import java.io.IOException;
import java.io.RandomAccessFile;
import java.nio.ByteBuffer;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Making a video smaller with the phone's codecs stood in for. The stand-ins keep the order rules of the real
 * ones: a writer takes its tracks before it starts, an encoder says its format before it gives media, its queue
 * is short, and whatever is opened has to be closed once.
 */
public final class VideoMakerTest {
    private static int assertions;
    private static final String PLACE = "+59.9139+010.7522/";
    private static final long PLAIN = LargeAttachment.PLAIN;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    // ---- the source and what goes wrong with it ------------------------------------------------------

    private static final class Fault {
        static final int NONE = 0, THROWS = 1, SILENT = 2, HANGS = 3;
    }

    private static final class Fake implements VideoCodecs {
        double seconds = 10;
        int sourceFps = 30;
        String video = "video/avc", audio = "audio/mp4a-latm";
        int width = 1920, height = 1080, rotation;
        long bytes = 80_000_000;
        boolean hdr, decoderSeesHdr;
        /** Each frame takes this long to read, as real ones take to convert. */
        int slowMs;
        /** What the encoder writes, as a share of what it was asked for. */
        double overshoot = 1.0;
        /** The least an encoder makes, whatever it is asked for. */
        int least;
        /** Where it goes wrong, and how. The call is named as below. */
        String at = "";
        int how = Fault.NONE;
        /** How many times it goes wrong before it behaves. */
        int times = Integer.MAX_VALUE;
        /** What the finished file is found to be, when it is not as the source. */
        double madeSeconds = -1, madeAudioSeconds = -1;
        boolean madeSilent, madeNoPicture, madeUnclean, madeEmpty;
        /** A source that does not say how long each of its tracks is. */
        boolean noTrackTimes;
        /** How often the sound encoder is asked before it puts out its first. */
        int soundLate;
        /** The most any writer was handed. */
        long mostWritten;
        /** Unblocks a hanging call. */
        final Object hang = new Object();
        boolean released;

        final List<Object> open = new ArrayList<>();
        final List<String> log = new ArrayList<>();
        int closedTwice;
        final List<String> encoders = new ArrayList<>();
        /** The last writer. */
        Writer writer;
        boolean toneMapped;

        void call(String name) throws IOException {
            if (!name.equals(at) || how == Fault.NONE || times <= 0) return;
            if (how == Fault.THROWS) {
                times--;
                throw new IllegalStateException("codec");
            }
            if (how == Fault.HANGS) {
                synchronized (hang) {
                    while (!released) {
                        try { hang.wait(); }
                        catch (InterruptedException ignored) { /* A codec is not interrupted. */ }
                    }
                }
            }
        }

        boolean silent(String name) { return how == Fault.SILENT && name.equals(at); }

        void unhang() {
            synchronized (hang) {
                released = true;
                hang.notifyAll();
            }
        }

        synchronized <T> T opened(T one) {
            open.add(one);
            return one;
        }

        synchronized void closed(Object one) {
            if (!open.remove(one)) closedTwice++;
        }

        synchronized boolean allClosed() { return open.isEmpty() && closedTwice == 0; }

        @Override public VideoRules.Facts facts() throws IOException {
            call("facts");
            VideoRules.Facts facts = new VideoRules.Facts();
            facts.bytes = bytes;
            facts.durationUs = facts.videoUs = (long) (seconds * 1e6);
            facts.audioUs = audio == null ? 0 : facts.durationUs;
            if (noTrackTimes) facts.videoUs = facts.audioUs = 0;
            facts.video = video;
            facts.audio = audio;
            facts.width = width;
            facts.height = height;
            facts.rotation = rotation;
            facts.fps = sourceFps;
            facts.videoBps = 20_000_000;
            facts.audioBps = 128_000;
            facts.channels = 2;
            facts.hdr = hdr;
            return facts;
        }

        @Override public Track track(boolean picture) throws IOException {
            call(picture ? "videoTrack" : "audioTrack");
            if (!picture && audio == null) return null;
            double step = picture ? 1e6 / sourceFps : 1024e6 / 48_000;
            return opened(new Reader(picture, (int) Math.ceil(seconds * 1e6 / step), step));
        }

        private final class Reader implements Track {
            final boolean picture;
            final int count;
            final double step;
            int next;

            Reader(boolean picture, int count, double step) {
                this.picture = picture;
                this.count = count;
                this.step = step;
            }

            @Override public Object format() { return picture ? "source video" : "source audio"; }
            @Override public long firstUs() { return 0; }
            @Override public long durationUs() { return (long) (seconds * 1e6); }
            @Override public int largest() { return 4096; }

            @Override public boolean read(ByteBuffer into, Packet packet) throws IOException {
                call(picture ? "readVideo" : "readAudio");
                if (picture && slowMs > 0) pause(slowMs);
                if (next >= count) return false;
                int size = picture ? 1000 : 300;
                into.clear();
                into.position(size);
                packet.set(0, size, (long) (next++ * step), true, false, false);
                return true;
            }

            @Override public void close() { closed(this); }
        }

        /** A decoder or an encoder, with a queue as short as a real one's. One thread may feed it while another takes. */
        private class Machine implements Codec {
            static final int DEPTH = 4;
            final String name;
            /** Made once, so that the stand-in allocates nothing for a frame either. */
            private final String onInput, onOutput;
            final long[] times_ = new long[DEPTH];
            final int[] sizes = new int[DEPTH];
            final boolean[] ends = new boolean[DEPTH];
            int head, queued, given = -1;
            final ByteBuffer in = ByteBuffer.allocateDirect(8192), out = ByteBuffer.allocateDirect(65536);
            boolean saidFormat, closed;
            /** Outputs needed before the format is said, as encoders do. */
            int before = 0;
            int late;

            Machine(String name) {
                this.name = name;
                onInput = name + ".input";
                onOutput = name + ".output";
            }

            synchronized void push(long time, int size, boolean end) {
                // One that puts nothing out takes no more once it is full.
                if (queued == DEPTH) return;
                int at_ = (head + queued) % DEPTH;
                times_[at_] = time;
                sizes[at_] = size;
                ends[at_] = end;
                queued++;
            }

            @Override public ByteBuffer input() throws IOException {
                call(onInput);
                synchronized (this) {
                    if (closed) throw new IllegalStateException();
                    if (queued == DEPTH) return null;
                    in.clear();
                    return in;
                }
            }

            @Override public void queue(int size, long timeUs, boolean end) throws IOException {
                push(timeUs, size, end);
            }

            @Override public void end() throws IOException {
                call(name + ".end");
                push(0, 0, true);
            }

            @Override public int output(Packet packet) throws IOException {
                call(onOutput);
                return take(packet);
            }

            private synchronized int take(Packet packet) {
                if (closed || given >= 0) throw new IllegalStateException();
                if (late > 0) {
                    late--;
                    return NOTHING;
                }
                if (silent(onOutput) || queued == 0 || queued <= before && !ends[(head + queued - 1) % DEPTH])
                    return NOTHING;
                before = 0;
                if (!saidFormat) {
                    saidFormat = true;
                    return FORMAT;
                }
                packet.set(0, sizes[head], times_[head], true, false, ends[head]);
                given = head;
                return 0;
            }

            @Override public ByteBuffer buffer(int index) {
                out.clear();
                return out;
            }

            @Override public Object format() { return name + " out"; }

            @Override public synchronized void release(int index, boolean render) throws IOException {
                if (given < 0) throw new IllegalStateException();
                given = -1;
                head = (head + 1) % DEPTH;
                queued--;
            }

            @Override public void close() {
                closed = true;
                closed(this);
                if (how == Fault.THROWS && at.equals(name + ".close")) throw new IllegalStateException("close");
            }
        }

        private final class Encoder extends Machine {
            final int bytesEach;
            private final String onQueue;

            Encoder(String name, int bytesEach) {
                super(name);
                onQueue = name + ".queue";
                this.bytesEach = bytesEach;
            }

            /** A frame or a piece of sound goes in; what comes out has the size the rate gives. */
            @Override public void queue(int size, long timeUs, boolean end) throws IOException {
                call(onQueue);
                push(timeUs, end ? 0 : name.equals("audioEncoder") ? (int) (size * overshoot / 12) : bytesEach, end);
            }
        }

        private final class Pictures extends Machine {
            Surface screen;

            Pictures() { super("videoDecoder"); }

            @Override public synchronized void release(int index, boolean render) throws IOException {
                long time = times_[head];
                if (render) {
                    if (screen.waiting) throw new IllegalStateException("a picture over another");
                    screen.waiting = true;
                    screen.polls = 0;
                    screen.time = time;
                }
                super.release(index, render);
            }
        }

        private final class Surface implements Screen {
            Encoder encoder;
            boolean waiting, closed;
            int polls;
            long time;

            @Override public boolean arrived() throws IOException {
                call("arrived");
                return !silent("arrived") && waiting && ++polls > 1;
            }

            @Override public void draw(long timeUs) throws IOException {
                call("draw");
                if (!waiting || closed) throw new IllegalStateException();
                // A full encoder would block here for ever.
                if (encoder.queued == Machine.DEPTH && !silent("videoEncoder.output"))
                    throw new IllegalStateException("drawn into a full encoder");
                waiting = false;
                encoder.push(timeUs, encoder.bytesEach, false);
            }

            @Override public void close() {
                closed = true;
                closed(this);
            }
        }

        @Override public int[] size(int w, int h) { return new int[] {w, h}; }

        @Override public Codec videoEncoder(int w, int h, int bps, int fps) throws IOException {
            encoders.add(w + "x" + h + "@" + fps + " " + bps);
            call("videoEncoder");
            Encoder made = new Encoder("videoEncoder", (int) (Math.max(least, bps * overshoot) / fps / 8));
            made.before = 2;
            return opened(made);
        }

        @Override public Screen screen(Codec encoder, int w, int h, double shrunk) throws IOException {
            call("screen");
            Surface screen = new Surface();
            screen.encoder = (Encoder) encoder;
            return opened(screen);
        }

        @Override public Codec videoDecoder(Object format, Screen screen, boolean toneMap) throws IOException {
            call("videoDecoder");
            if (decoderSeesHdr && !toneMap) throw new VideoRules.Hdr();
            toneMapped = toneMap;
            Pictures made = new Pictures();
            made.screen = (Surface) screen;
            return opened(made);
        }

        @Override public Codec audioDecoder(Object format) throws IOException {
            call("audioDecoder");
            return opened(new Machine("audioDecoder") {
                @Override public void queue(int size, long timeUs, boolean end) throws IOException {
                    push(timeUs, end ? 0 : 4096, end);
                }
            });
        }

        @Override public int[] pcm(Object format) { return new int[] {48_000, 2}; }

        @Override public Codec audioEncoder(int rate, int channels, int bps) throws IOException {
            call("audioEncoder");
            Encoder made = new Encoder("audioEncoder", 0);
            made.late = soundLate;
            return opened(made);
        }

        final class Writer implements Muxer {
            final File file;
            final int rotation;
            final List<String> tracks = new ArrayList<>();
            final long[] last = new long[2];
            final long[] count = new long[2];
            final long[] ended = new long[2];
            long total;
            boolean started, finished, backwards;

            Writer(File file, int rotation) {
                this.file = file;
                this.rotation = rotation;
                Arrays.fill(last, -1);
            }

            @Override public int add(Object format) throws IOException {
                call("add");
                if (started) throw new IllegalStateException("added after start");
                tracks.add((String) format);
                return tracks.size() - 1;
            }

            @Override public void start() throws IOException {
                call("start");
                if (started || tracks.isEmpty()) throw new IllegalStateException();
                started = true;
            }

            @Override public void write(int track, ByteBuffer data, Packet packet) throws IOException {
                call("write");
                if (!started || finished || data == null || packet.timeUs < 0) throw new IllegalStateException();
                if (packet.size == 0 && packet.end) {
                    ended[track] = packet.timeUs;
                    return;
                }
                if (packet.timeUs < last[track]) backwards = true;
                last[track] = Math.max(last[track], packet.timeUs);
                count[track]++;
                total += packet.size;
                mostWritten = Math.max(mostWritten, total);
            }

            @Override public void finish() throws IOException {
                call("finish");
                if (!started) throw new IllegalStateException();
                finished = true;
                if (!madeEmpty) movie(file, total, tracks.size() > 1, madeUnclean);
            }

            @Override public void close() { closed(this); }
        }

        @Override public Muxer muxer(File out, int rotation) throws IOException {
            call("muxer");
            writer = new Writer(out, rotation);
            return opened(writer);
        }

        /** How many finished files come out as noise. */
        int noise;

        @Override public boolean alike(File made, VideoRules.Facts source) { return noise-- <= 0; }

        @Override public VideoRules.Facts check(File made) throws IOException {
            call("check");
            VideoRules.Facts facts = new VideoRules.Facts();
            facts.bytes = made.length();
            facts.durationUs = facts.videoUs = (long) ((madeSeconds < 0 ? seconds : madeSeconds) * 1e6);
            facts.video = madeNoPicture ? null : "video/avc";
            facts.audio = audio == null || madeSilent ? null : "audio/mp4a-latm";
            facts.audioUs = facts.audio == null ? 0
                    : (long) ((madeAudioSeconds < 0 ? seconds : madeAudioSeconds) * 1e6);
            facts.width = 1280;
            facts.height = 720;
            return facts;
        }
    }

    // ---- an MP4 as a writer leaves it: dated, and here also with a place -----------------------------

    private static byte[] join(byte[]... parts) {
        int size = 0;
        for (byte[] part : parts) size += part.length;
        ByteBuffer out = ByteBuffer.allocate(size);
        for (byte[] part : parts) out.put(part);
        return out.array();
    }

    private static byte[] text(String text) { return text.getBytes(java.nio.charset.StandardCharsets.ISO_8859_1); }

    private static byte[] be(long value, int count) {
        byte[] out = new byte[count];
        for (int i = 0; i < count; i++) out[i] = (byte) (value >>> 8 * (count - 1 - i));
        return out;
    }

    private static byte[] box(String name, byte[]... body) {
        byte[] all = join(body);
        return join(be(8 + all.length, 4), text(name), all);
    }

    /** A header with two four-byte times, or two eight-byte ones. */
    private static byte[] header(String name, int version) {
        return box(name, new byte[] {(byte) version, 0, 0, 0}, be(0xD0000000L, version == 1 ? 8 : 4),
                be(0xD0000001L, version == 1 ? 8 : 4), be(600, 4), be(6000, 4), new byte[60]);
    }

    private static byte[] trak(String handler, long sample) {
        return box("trak", header("tkhd", 0), box("mdia", header("mdhd", 1),
                box("hdlr", new byte[8], text(handler), new byte[13]),
                box("minf", box("stbl", box("stco", new byte[4], be(1, 4), be(sample, 4))))));
    }

    private static void movie(File file, long media, boolean sound, boolean unclean) throws IOException {
        byte[] ftyp = box("ftyp", text("mp42"), new byte[4], text("isommp42"));
        long sample = ftyp.length + 8;
        byte[] tracks = sound ? join(trak("vide", sample), trak("soun", sample))
                : trak("vide", sample);
        // A text track can hold a place over time, which no cleaner here reads.
        if (unclean) tracks = join(tracks, trak("text", sample));
        byte[] moov = box("moov", header("mvhd", 0), tracks, box("udta", box("\u00a9xyz", text(PLACE))));
        try (RandomAccessFile out = new RandomAccessFile(file, "rw")) {
            out.setLength(0);
            out.write(ftyp);
            out.write(be(8 + media, 4));
            out.write(text("mdat"));
            out.seek(sample + media);
            out.write(moov);
        }
    }

    // ---- running it ----------------------------------------------------------------------------------

    private static final class Person implements VideoMaker.Watch {
        final AtomicBoolean cancel = new AtomicBoolean();
        /** Cancels once this far. */
        int cancelAt = 101;
        int furthest = -1, reports;
        boolean backwards;

        @Override public boolean cancelled() { return cancel.get(); }

        @Override public synchronized void at(int percent) {
            if (percent < furthest) backwards = true;
            furthest = Math.max(furthest, percent);
            reports++;
            if (percent >= cancelAt) cancel.set(true);
        }
    }

    private static MediaFiles files;
    private static File root;

    private static VideoMaker maker() { return new VideoMaker(() -> {}, 400, 300); }

    private static VideoMaker.Result make(Fake codecs, long limit) throws IOException {
        return maker().make(codecs, limit, false, true, files, new Person());
    }

    private static String refused(Fake codecs, long limit) {
        try { make(codecs, limit).data.release(); }
        catch (VideoRules.Refused no) { return no.getMessage(); }
        catch (IOException other) { return "not a refusal: " + other; }
        return null;
    }

    /** No file, no codec, no room kept. */
    private static void clean(Fake codecs, String what) {
        check(codecs.allClosed(), what + ": everything closed once: " + codecs.open + " " + codecs.closedTwice);
        String[] left = files.directory.list();
        check(left == null || left.length == 0, what + ": no file left");
        check(MediaData.held() == 0, what + ": nothing held");
        long whole = files.take(false, MediaFiles.CAP), second = files.take(false, MediaFiles.CAP),
                third = files.take(false, MediaFiles.CAP);
        MediaFiles.giveBack(third);
        MediaFiles.giveBack(second);
        MediaFiles.giveBack(whole);
        check(third == MediaFiles.LARGEST, what + ": no room kept");
    }

    public static void main(String[] args) throws Exception {
        root = java.nio.file.Files.createTempDirectory("video-test").toFile();
        files = MediaFiles.in(root);
        try {
            // They mostly wait, and count for their own thread alone, so they run beside the rest.
            Memory[] memory = {new Memory("audio/mp4a-latm"), new Memory("audio/opus")};
            for (Memory one : memory) one.start();
            converted();
            repacked();
            silentVideo();
            soundEncodedAgain();
            overTheLimit();
            noise();
            checkedResult();
            hdr();
            codecTrouble();
            cancel();
            stalls();
            crawls();
            oneAtATime();
            room();
            for (Memory one : memory) one.told();
        } finally {
            String[] left = files.directory.list();
            if (left != null) for (String name : left) new File(files.directory, name).delete();
            files.directory.delete();
            root.delete();
        }
        System.out.println("VideoMakerTest: " + assertions + " assertions OK");
    }

    private static void converted() throws Exception {
        Fake codecs = new Fake();
        codecs.seconds = 60;
        codecs.sourceFps = 60;
        codecs.rotation = 90;
        Person person = new Person();
        VideoMaker.Result made = maker().make(codecs, PLAIN, false, true, files, person);
        check(made.width == 720 && made.height == 1280 && !made.repacked, "upright, at most 1280");
        Fake.Writer writer = codecs.writer;
        check(writer.rotation == 90, "the turn is written, not drawn");
        check(codecs.encoders.size() == 1 && codecs.encoders.get(0).startsWith("1280x720@30 "), "coded as it lies");
        check(writer.tracks.equals(Arrays.asList("videoEncoder out", "source audio")), "AAC is copied: " + writer.tracks);
        check(Math.abs(writer.count[0] - 1800) <= 1, "half the frames of 60: " + writer.count[0]);
        check(writer.count[1] == 2813, "every piece of sound: " + writer.count[1]);
        check(!writer.backwards && writer.finished, "in order, and completed");
        check(writer.ended[0] == 60_000_000 && writer.ended[1] == 60_000_000, "the last samples have their length");
        check(made.data.length() > 1_000_000 && made.data.length() <= PLAIN, "within the limit");
        check(made.peak >= made.data.length(), "the most it was");
        check(person.furthest >= 99 && !person.backwards, "progress to the end: " + person.furthest);
        String[] left = files.directory.list();
        check(left.length == 0, "the name is gone once it is held");
        byte[] file = new byte[(int) made.data.length()];
        for (int at = 0; at < file.length; at += made.data.readAt(at, file, at, file.length - at)) {}
        String all = new String(file, java.nio.charset.StandardCharsets.ISO_8859_1);
        check(!all.contains(PLACE) && !all.contains("\u00a9xyz"), "no place");
        check(all.indexOf("\u00d0\0\0") < 0, "no date in any header");
        byte[] again = file.clone();
        check(Boolean.TRUE.equals(MediaCleaner.cleanMovie(ByteBuffer.wrap(again))) && Arrays.equals(again, file),
                "the cleaner reads it, and finds nothing to do");
        made.data.release();
        clean(codecs, "converted");
    }

    private static void repacked() throws Exception {
        Fake codecs = new Fake();
        codecs.bytes = 9_000_000;
        codecs.video = "video/hevc";
        VideoMaker.Result made = make(codecs, PLAIN);
        check(made.repacked && codecs.encoders.isEmpty(), "moved without encoding");
        check(made.width == 1920 && made.height == 1080, "at its own size");
        check(codecs.writer.tracks.equals(Arrays.asList("source video", "source audio")), "both streams as they are");
        check(codecs.writer.count[0] == 300 && codecs.writer.count[1] == 469, "every sample");
        made.data.release();
        clean(codecs, "repacked");
        // A writer that will not take the streams: encoded instead.
        codecs = new Fake();
        codecs.bytes = 9_000_000;
        codecs.at = "add";
        codecs.how = Fault.THROWS;
        codecs.times = 1;
        made = make(codecs, PLAIN);
        check(!made.repacked && codecs.encoders.size() == 1, "encoded when moving fails");
        made.data.release();
        clean(codecs, "repack then encode");
    }

    private static void silentVideo() throws Exception {
        Fake codecs = new Fake();
        codecs.audio = null;
        VideoMaker.Result made = make(codecs, PLAIN);
        check(codecs.writer.tracks.equals(Arrays.asList("videoEncoder out")), "one track");
        made.data.release();
        clean(codecs, "silent");
    }

    private static void soundEncodedAgain() throws Exception {
        Fake codecs = new Fake();
        codecs.audio = "audio/opus";
        VideoMaker.Result made = make(codecs, PLAIN);
        check(codecs.writer.tracks.equals(Arrays.asList("videoEncoder out", "audioEncoder out")), "AAC is made");
        // 469 buffers of 4096 bytes, handed to the encoder two to one of its inputs or one to one.
        check(codecs.writer.count[1] >= 469 && !codecs.writer.backwards, "all of the sound: " + codecs.writer.count[1]);
        check(Math.abs(codecs.writer.ended[1] - 10_000_000) < 1, "to its end");
        made.data.release();
        clean(codecs, "sound encoded");
        codecs = new Fake();
        codecs.audio = "audio/opus";
        codecs.soundLate = 40;
        make(codecs, PLAIN).data.release();
        check(codecs.writer.tracks.equals(Arrays.asList("videoEncoder out", "audioEncoder out")),
                "the writer waits for the sound: " + codecs.writer.tracks);
        clean(codecs, "sound late");
    }

    private static void overTheLimit() throws Exception {
        Fake codecs = new Fake();
        codecs.seconds = 60;
        codecs.overshoot = 1.3;
        VideoMaker.Result made = make(codecs, PLAIN);
        check(codecs.encoders.size() == 2 && codecs.encoders.get(1).startsWith("854x480"),
                "an encoder that runs over is tried smaller: " + codecs.encoders);
        check(made.width == 854 && made.height == 480 && made.data.length() <= PLAIN, "which fits");
        made.data.release();
        clean(codecs, "smaller");
        codecs = new Fake();
        codecs.seconds = 60;
        codecs.overshoot = 3;
        made = make(codecs, PLAIN);
        check(codecs.encoders.size() == 2, "far over is corrected at once: " + codecs.encoders);
        check(made.data.length() <= PLAIN && made.data.length() > PLAIN / 2, "to what fits, not to little: "
                + made.data.length());
        made.data.release();
        clean(codecs, "corrected");
        // Only the smaller size is tried, and once more when that ran over.
        codecs = new Fake();
        codecs.seconds = 150;
        codecs.overshoot = 1.5;
        make(codecs, PLAIN).data.release();
        check(codecs.encoders.stream().allMatch(one -> one.startsWith("854x480")) && codecs.encoders.size() <= 3,
                "the last way is tried again: " + codecs.encoders);
        clean(codecs, "last way");
        codecs = new Fake();
        codecs.seconds = 60;
        codecs.least = 12_000_000;
        check(VideoRules.TOO_BIG.equals(refused(codecs, PLAIN)), "one that always runs over is refused");
        check(codecs.mostWritten <= PLAIN * 0.95, "and is given up on early: " + codecs.mostWritten);
        check(codecs.encoders.size() <= 3, "without trying for ever: " + codecs.encoders);
        clean(codecs, "too big");
    }

    private static void noise() throws Exception {
        Fake codecs = new Fake();
        codecs.seconds = 60;
        codecs.noise = 1;
        make(codecs, PLAIN).data.release();
        check(codecs.encoders.size() == 2, "one that shows something else is made again: " + codecs.encoders);
        clean(codecs, "noise once");
        codecs = new Fake();
        codecs.seconds = 60;
        codecs.noise = 99;
        check(VideoRules.FAILED.equals(refused(codecs, PLAIN)), "and never offered");
        clean(codecs, "noise");
    }

    private static void checkedResult() {
        Object[][] wrong = {
                {"short", (java.util.function.Consumer<Fake>) f -> f.madeSeconds = 9.4},
                {"long", (java.util.function.Consumer<Fake>) f -> f.madeSeconds = 10.6},
                {"no picture", (java.util.function.Consumer<Fake>) f -> f.madeNoPicture = true},
                {"no sound", (java.util.function.Consumer<Fake>) f -> f.madeSilent = true},
                {"half the sound", (java.util.function.Consumer<Fake>) f -> f.madeAudioSeconds = 5},
                {"empty", (java.util.function.Consumer<Fake>) f -> f.madeEmpty = true},
                {"not clean", (java.util.function.Consumer<Fake>) f -> f.madeUnclean = true}};
        for (Object[] one : wrong) {
            Fake codecs = new Fake();
            @SuppressWarnings("unchecked")
            java.util.function.Consumer<Fake> broken = (java.util.function.Consumer<Fake>) one[1];
            broken.accept(codecs);
            String why = refused(codecs, PLAIN);
            check(VideoRules.FAILED.equals(why), one[0] + " is never offered: " + why);
            clean(codecs, (String) one[0]);
        }
        for (double seconds : new double[] {9.4, 10.6}) {
            Fake codecs = new Fake();
            codecs.noTrackTimes = true;
            codecs.madeSeconds = seconds;
            check(VideoRules.FAILED.equals(refused(codecs, PLAIN)), "a wrong length in all: " + seconds);
            clean(codecs, "wrong length");
        }
        Fake near = new Fake();
        near.madeSeconds = 10.4;
        check(refused(near, PLAIN) == null, "within half a second will do");
    }

    private static void hdr() throws Exception {
        Fake codecs = new Fake();
        codecs.hdr = true;
        VideoMaker.Result made = make(codecs, PLAIN);
        check(codecs.toneMapped, "normal colour is asked for");
        made.data.release();
        clean(codecs, "HDR");
        codecs = new Fake();
        codecs.decoderSeesHdr = true;
        made = make(codecs, PLAIN);
        check(codecs.toneMapped, "found out by the decoder, planned again");
        made.data.release();
        clean(codecs, "late HDR");
        codecs = new Fake();
        codecs.decoderSeesHdr = true;
        String why = null;
        try { maker().make(codecs, PLAIN, false, false, files, new Person()); }
        catch (VideoRules.Refused no) { why = no.getMessage(); }
        check(VideoRules.NO_HDR.equals(why), "an Android that cannot says so: " + why);
        clean(codecs, "no HDR");
    }

    private static void codecTrouble() {
        String[] calls = {"videoTrack", "audioTrack", "readVideo", "readAudio", "muxer", "videoEncoder", "screen",
                "videoDecoder", "audioDecoder", "audioEncoder", "videoDecoder.input", "videoDecoder.output",
                "videoEncoder.output", "videoEncoder.end", "arrived", "draw", "audioDecoder.output",
                "audioEncoder.output", "add", "start", "write", "finish", "check"};
        for (String call : calls) {
            Fake codecs = new Fake();
            codecs.audio = "audio/opus";
            codecs.at = call;
            codecs.how = Fault.THROWS;
            String why = refused(codecs, PLAIN);
            check(VideoRules.FAILED.equals(why), call + " throwing is a clear refusal: " + why);
            clean(codecs, call + " throws");
        }
        Fake codecs = new Fake();
        codecs.at = "facts";
        codecs.how = Fault.THROWS;
        check(VideoRules.UNREADABLE.equals(refused(codecs, PLAIN)), "a file that cannot be read says that");
        clean(codecs, "facts throw");
        codecs = new Fake();
        codecs.at = "videoDecoder.close";
        codecs.how = Fault.THROWS;
        check(refused(codecs, PLAIN) == null, "a codec that fails to close keeps nothing else open");
        check(codecs.allClosed(), "all closed");
    }

    private static void cancel() throws Exception {
        Fake codecs = new Fake();
        codecs.seconds = 120;
        codecs.slowMs = 1;
        Person person = new Person();
        person.cancelAt = 5;
        long before = System.nanoTime();
        boolean told = false;
        try { maker().make(codecs, PLAIN, false, true, files, person).data.release(); }
        catch (LargeAttachment.Cancelled expected) { told = true; }
        check(told && System.nanoTime() - before < 1_000_000_000L, "Cancel ends it within a second");
        check(person.furthest < 60, "part way: " + person.furthest);
        Thread.sleep(100);
        clean(codecs, "cancelled");
        // While a call into a codec never returns.
        codecs = new Fake();
        codecs.at = "videoDecoder.output";
        codecs.how = Fault.HANGS;
        Person waiting = new Person();
        new Thread(() -> {
            pause(100);
            waiting.cancel.set(true);
        }).start();
        before = System.nanoTime();
        told = false;
        try { new VideoMaker(() -> {}, 5_000, 300).make(codecs, PLAIN, false, true, files, waiting); }
        catch (LargeAttachment.Cancelled expected) { told = true; }
        long took = (System.nanoTime() - before) / 1_000_000;
        check(told && took < 1_100, "also when the codec hangs: " + took);
        check(files.directory.list().length == 0, "the file is gone at once");
        codecs.unhang();
        settle(codecs);
        clean(codecs, "cancelled while hung");
    }

    private static void stalls() throws Exception {
        for (String call : new String[] {"videoDecoder.output", "videoEncoder.output", "arrived"}) {
            Fake codecs = new Fake();
            codecs.at = call;
            codecs.how = Fault.SILENT;
            long before = System.nanoTime();
            String why = refused(codecs, PLAIN);
            long took = (System.nanoTime() - before) / 1_000_000;
            // The sound is done by then, so nothing at all comes out.
            check(VideoMaker.STALLED.equals(why) && took >= 400 && took < 3_000, call + " silent: " + why + " " + took);
            check(codecs.encoders.size() == 1, "a stall is not tried again");
            clean(codecs, call + " silent");
        }
        Fake codecs = new Fake();
        codecs.at = "videoEncoder";
        codecs.how = Fault.HANGS;
        check(VideoMaker.STALLED.equals(refused(codecs, PLAIN)), "a call that never returns");
        check(files.directory.list().length == 0, "leaves no file");
        // Nothing more is converted while that thread is stuck.
        Fake next = new Fake();
        check(VideoMaker.STUCK.equals(refused(next, PLAIN)), "said plainly");
        check(next.log.isEmpty() && next.encoders.isEmpty(), "and nothing started");
        codecs.unhang();
        settle(codecs);
        clean(codecs, "hung");
        check(refused(next, PLAIN) == null, "once it returns, conversion works again");
    }

    /** Something keeps coming out, so it is no stall, yet it would never be done. */
    private static void crawls() throws Exception {
        Fake codecs = new Fake();
        codecs.seconds = 120;
        codecs.slowMs = 5;
        long before = System.nanoTime();
        String why = null;
        try { new VideoMaker(() -> {}, 5_000, 300, 300, 0).make(codecs, PLAIN, false, true, files, new Person())
                .data.release(); }
        catch (VideoRules.Refused no) { why = no.getMessage(); }
        long took = (System.nanoTime() - before) / 1_000_000;
        check(VideoMaker.TOO_SLOW.equals(why) && took >= 300 && took < 2_000, "a crawl is given up on: " + why + " " + took);
        settle(codecs);
        clean(codecs, "crawling");
    }

    private static void settle(Fake codecs) {
        for (int i = 0; i < 200 && !(codecs.allClosed() && files.directory.list().length == 0); i++) pause(10);
        pause(50);
    }

    private static void pause(long millis) {
        try { Thread.sleep(millis); }
        catch (InterruptedException e) { throw new AssertionError(e); }
    }

    private static void oneAtATime() throws Exception {
        Fake first = new Fake(), second = new Fake();
        first.at = "videoEncoder";
        first.how = Fault.HANGS;
        Throwable[] failed = new Throwable[2];
        Thread one = new Thread(() -> {
            try { new VideoMaker(() -> {}, 5_000, 300).make(first, PLAIN, false, true, files, new Person()).data.release(); }
            catch (Throwable e) { failed[0] = e; }
        });
        one.start();
        pause(150);
        long asked = System.nanoTime();
        check(new VideoMaker(() -> {}, 5_000, 300).facts(new Fake(), () -> false).width == 1920
                && System.nanoTime() - asked < 1_000_000_000L, "what a video is can be read meanwhile");
        boolean[] ran = {false};
        Thread two = new Thread(() -> {
            try {
                VideoMaker.Result made = new VideoMaker(() -> ran[0] = true, 5_000, 300)
                        .make(second, PLAIN, false, true, files, new Person());
                made.data.release();
            } catch (Throwable e) { failed[1] = e; }
        });
        two.start();
        pause(200);
        check(!ran[0] && second.encoders.isEmpty(), "one video at a time");
        first.unhang();
        one.join(5_000);
        two.join(5_000);
        check(failed[0] == null && failed[1] == null && ran[0], "then the next: " + Arrays.toString(failed));
        clean(first, "first");
        clean(second, "second");
    }

    private static void room() {
        Fake codecs = new Fake();
        long whole = files.take(false, MediaFiles.CAP), second = files.take(false, MediaFiles.CAP),
                last = files.take(false, MediaFiles.LARGEST - 2_000_000);
        boolean told = false;
        try { make(codecs, PLAIN); }
        catch (LargeAttachment.NoRoom expected) { told = true; }
        catch (IOException other) { /* Not the one. */ }
        check(told && codecs.encoders.isEmpty(), "no room is said before anything is encoded");
        MediaFiles.giveBack(last);
        MediaFiles.giveBack(second);
        MediaFiles.giveBack(whole);
        clean(codecs, "no room");
    }

    /** What is allocated on the working thread does not grow with the length. */
    private static final class Memory extends Thread {
        private final String sound;
        private final long[] used = new long[2];
        private final int[] seconds = {20, 600};
        private Throwable failed;

        Memory(String sound) { this.sound = sound; }

        @Override public void run() {
            try { measure(); }
            catch (Exception | Error broken) { failed = broken; }
        }

        private void measure() throws Exception {
            com.sun.management.ThreadMXBean threads =
                    (com.sun.management.ThreadMXBean) java.lang.management.ManagementFactory.getThreadMXBean();
            // Once before, so that loading classes is not counted.
            for (int i = -1; i < 2; i++) {
                Fake codecs = new Fake();
                codecs.seconds = seconds[Math.max(0, i)];
                codecs.audio = sound;
                codecs.bytes = 300_000_000;
                VideoRules.Facts facts = codecs.facts();
                VideoRules.Attempt attempt = VideoRules.plan(facts, LargeAttachment.ENCRYPTED, true).get(0);
                File out = File.createTempFile("memory", ".mp4", root);
                long id = Thread.currentThread().getId();
                long before = threads.getThreadAllocatedBytes(id);
                VideoPump.run(codecs, facts, attempt, out, Long.MAX_VALUE, () -> false, permille -> {});
                long bytes = threads.getThreadAllocatedBytes(id) - before;
                out.delete();
                if (i >= 0) used[i] = bytes;
            }
        }

        void told() throws Exception {
            join();
            if (failed != null) throw new AssertionError("memory of " + sound, failed);
            System.out.println("PEAK java convert " + sound + ": " + seconds[0] + " s " + used[0] + " bytes, "
                    + seconds[1] + " s " + used[1] + " bytes allocated");
            // Thirty times the frames; a few bytes for each would be far over this.
            check(used[0] > 0 && used[1] < used[0] + 100_000, "no allocation for a frame: " + used[0] + " " + used[1]);
        }
    }
}
