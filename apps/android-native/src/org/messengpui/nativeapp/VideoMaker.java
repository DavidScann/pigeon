package org.messengpui.nativeapp;

import java.io.File;
import java.io.IOException;
import java.io.RandomAccessFile;
import java.nio.channels.FileChannel;
import java.util.ArrayList;
import java.util.List;
import java.util.function.BooleanSupplier;
import java.util.function.IntConsumer;

/**
 * Makes a video that one chat takes, in a private file as {@link MediaFiles} holds them: the ways {@link VideoRules}
 * names are tried in turn, and a result is handed out only after it has been read again. No Android types,
 * host-tested.
 *
 * <p>One video at a time in the whole process, on a thread of its own. The caller waits and watches it: a cancel, or
 * a codec that puts nothing out for {@link #STALL_MS}, ends the wait within a second even when a call into the codec
 * never returns. Such a thread is left to close what it holds when it does return, and nothing more is converted
 * until then. A converter that only crawls is given up on too, after a time that follows from the video's length.
 */
final class VideoMaker {
    static final long STALL_MS = 10_000;
    /** How long an ending thread is waited for. */
    static final long END_MS = 900;
    /** The most a conversion takes: this, and {@link #SLOW_TIMES} the video's length. */
    static final long SLOW_MS = 120_000;
    static final long SLOW_TIMES = 10;

    static final String STALLED = "This phone\u2019s video converter stopped responding, so the video wasn\u2019t sent";
    static final String STUCK = "This phone\u2019s video converter stopped responding. Restart the app to try again";
    static final String TOO_SLOW = "This phone\u2019s video converter is too slow for this video, so it wasn\u2019t sent";

    static final class Result {
        /** The finished file, which the caller lets go of. */
        final MediaData data;
        /** As shown. */
        final int width, height;
        final boolean repacked;
        /** The largest the file was while it was written. */
        final long peak;

        Result(MediaData data, int width, int height, boolean repacked, long peak) {
            this.data = data;
            this.width = width;
            this.height = height;
            this.repacked = repacked;
            this.peak = peak;
        }
    }

    /** How the person waits. */
    interface Watch {
        /** Asked often, on the calling thread. */
        boolean cancelled();
        /** How far the picture is, 0 to 100. Any thread. */
        void at(int percent);
    }

    private interface Work<T> {
        T run(Job job) throws IOException;
        /** For a result nobody waits for any more. */
        default void drop(T result) {}
    }

    /** What the waiting thread and the working one share. Guarded by itself, but for the volatiles. */
    private static final class Job {
        volatile boolean stop;
        volatile long beat = System.nanoTime();
        final long began = beat;
        /** How long it may take in all, in nanoseconds; set once the length is known. */
        volatile long most = Long.MAX_VALUE;
        /** Being written; deleted by whichever thread ends first. */
        File file;
        boolean left, over;
        Object result;
        Throwable failure;

        void beat() { beat = System.nanoTime(); }
    }

    /** The one working thread of the process, and whether it was given up on. Guarded by the class. */
    private static Thread working;
    private static boolean stuck;

    private final long stallMs, endMs, slowMs, slowTimes;
    /** Run first on the working thread. */
    private final Runnable background;

    VideoMaker(Runnable background) { this(background, STALL_MS, END_MS); }

    VideoMaker(Runnable background, long stallMs, long endMs) {
        this(background, stallMs, endMs, SLOW_MS, SLOW_TIMES);
    }

    VideoMaker(Runnable background, long stallMs, long endMs, long slowMs, long slowTimes) {
        this.background = background;
        this.stallMs = stallMs;
        this.endMs = endMs;
        this.slowMs = slowMs;
        this.slowTimes = slowTimes;
    }

    /** What the source is, read under the same watch. It uses no codec, so it does not wait for a conversion. */
    VideoRules.Facts facts(VideoCodecs codecs, BooleanSupplier cancelled) throws IOException {
        return supervise(job -> codecs.facts(), false, cancelled);
    }

    /**
     * Blocks until the video is made or cannot be.
     *
     * @param limit the most the chat takes
     * @param sealed leaves room for the copy that sealing makes
     * @param toneMaps whether this Android can bring high dynamic range to normal colour
     * @throws LargeAttachment.Cancelled when the person gave up
     * @throws LargeAttachment.NoRoom when there is not the room
     * @throws VideoRules.Refused with words for the person otherwise
     */
    Result make(VideoCodecs codecs, long limit, boolean sealed, boolean toneMaps, MediaFiles files, Watch watch)
            throws IOException {
        return supervise(new Work<Result>() {
            @Override public Result run(Job job) throws IOException {
                return attempts(codecs, limit, sealed, toneMaps, files, watch, job);
            }
            @Override public void drop(Result result) { result.data.release(); }
        }, true, watch::cancelled);
    }

    /** @param takesTurn whether this is a conversion, of which there is one at a time */
    @SuppressWarnings("unchecked")
    private <T> T supervise(Work<T> work, boolean takesTurn, BooleanSupplier cancelled) throws IOException {
        Job job = new Job();
        Thread thread = new Thread(() -> {
            T made = null;
            Throwable failure = null;
            try {
                background.run();
                made = work.run(job);
            } catch (IOException | RuntimeException | Error failed) {
                failure = failed;
            }
            synchronized (job) {
                if (job.left) {
                    if (made != null) work.drop(made);
                } else {
                    job.result = made;
                    job.failure = failure;
                    job.over = true;
                }
            }
        }, "video");
        thread.setDaemon(true);
        if (takesTurn) start(thread, cancelled);
        else thread.start();
        boolean stalled = false, slow = false;
        while (thread.isAlive()) {
            join(thread, 50);
            boolean given = cancelled.getAsBoolean() || Thread.currentThread().isInterrupted();
            stalled = !given && System.nanoTime() - job.beat > stallMs * 1_000_000;
            slow = !given && !stalled && System.nanoTime() - job.began > job.most;
            if (!given && !stalled && !slow) continue;
            job.stop = true;
            join(thread, endMs);
            break;
        }
        synchronized (job) {
            // A stop that came in time counts, whatever the thread then made.
            if (!job.stop && job.over) {
                if (job.failure == null) return (T) job.result;
                throw refusal(job.failure);
            }
            job.left = true;
            if (job.result != null) work.drop((T) job.result);
            if (job.file != null) job.file.delete();
        }
        if (thread.isAlive()) giveUp(thread);
        if (stalled) throw new VideoRules.Refused(STALLED);
        if (slow) throw new VideoRules.Refused(TOO_SLOW);
        throw new LargeAttachment.Cancelled();
    }

    private static void join(Thread thread, long millis) {
        try { thread.join(Math.max(1, millis)); }
        catch (InterruptedException stopped) { Thread.currentThread().interrupt(); }
    }

    /** Waits its turn. */
    private static void start(Thread thread, BooleanSupplier cancelled) throws IOException {
        while (true) {
            synchronized (VideoMaker.class) {
                if (working == null || !working.isAlive()) {
                    stuck = false;
                    working = thread;
                    thread.start();
                    return;
                }
                if (stuck) throw new VideoRules.Refused(STUCK);
            }
            if (cancelled.getAsBoolean()) throw new LargeAttachment.Cancelled();
            try { Thread.sleep(50); }
            catch (InterruptedException stopped) { throw new LargeAttachment.Cancelled(); }
        }
    }

    private static synchronized void giveUp(Thread thread) {
        if (working == thread) stuck = true;
    }

    private static IOException refusal(Throwable failure) {
        if (failure instanceof LargeAttachment.Cancelled || failure instanceof LargeAttachment.NoRoom
                || failure instanceof VideoRules.Refused) return (IOException) failure;
        if (failure instanceof VideoPump.Stopped) return new LargeAttachment.Cancelled();
        if (failure instanceof OutOfMemoryError)
            return new VideoRules.Refused("Not enough memory to convert this video");
        return new VideoRules.Refused(VideoRules.FAILED);
    }

    private Result attempts(VideoCodecs codecs, long limit, boolean sealed, boolean toneMaps, MediaFiles files,
            Watch watch, Job job) throws IOException {
        VideoRules.Facts facts;
        try { facts = codecs.facts(); }
        catch (VideoRules.Refused refused) { throw refused; }
        catch (IOException | RuntimeException unreadable) { throw new VideoRules.Refused(VideoRules.UNREADABLE); }
        job.beat();
        job.most = (slowMs + slowTimes * (facts.durationUs / 1000)) * 1_000_000;
        List<VideoRules.Attempt> attempts = VideoRules.plan(facts, limit, toneMaps);
        long room = files.take(sealed, limit);
        try {
            boolean overran = false, corrected = false;
            for (int i = 0; i < attempts.size(); i++) {
                VideoRules.Attempt attempt = attempts.get(i);
                // Room for what this way is expected to write, before it starts.
                long expected = attempt.repack ? facts.bytes : Math.min(limit,
                        (long) ((attempt.videoBps + (long) VideoRules.AUDIO_BPS) * (facts.durationUs / 8e6)));
                if (room < expected) throw new LargeAttachment.NoRoom();
                try {
                    return attempt(codecs, facts, attempt, files, Math.min(limit, room), watch, job);
                } catch (VideoPump.Stopped | LargeAttachment.Cancelled stopped) {
                    throw stopped;
                } catch (VideoPump.Over over) {
                    // Over the room rather than the limit: a smaller one is not tried.
                    if (room < limit) throw new LargeAttachment.NoRoom();
                    overran = true;
                    // The next way, or once more the last one, at the rate this encoder has shown it needs.
                    if (!attempt.repack) {
                        boolean last = i + 1 == attempts.size();
                        VideoRules.Attempt next = VideoRules.leaner(last ? attempt : attempts.get(i + 1), attempt,
                                over.times);
                        attempts = new ArrayList<>(attempts);
                        if (last && !corrected && next != null) attempts.add(next);
                        else if (!last && next != null) attempts.set(i + 1, next);
                        corrected |= last;
                    }
                } catch (VideoRules.Hdr hdr) {
                    if (facts.hdr) throw new VideoRules.Refused(VideoRules.NO_HDR);
                    // Planned again, now that it is known.
                    facts.hdr = true;
                    attempts = VideoRules.plan(facts, limit, toneMaps);
                    i = -1;
                } catch (VideoRules.Refused refused) {
                    throw refused;
                } catch (IOException | RuntimeException broken) {
                    // A codec that fails one way may manage the next.
                }
                if (job.stop) throw new LargeAttachment.Cancelled();
                job.beat();
            }
            throw new VideoRules.Refused(overran ? VideoRules.TOO_BIG : facts.hdr ? VideoRules.NO_HDR
                    : VideoRules.FAILED);
        } finally {
            MediaFiles.giveBack(room);
        }
    }

    private Result attempt(VideoCodecs codecs, VideoRules.Facts facts, VideoRules.Attempt attempt, MediaFiles files,
            long most, Watch watch, Job job) throws IOException {
        File out = File.createTempFile("video", ".mp4", files.directory);
        try {
            synchronized (job) {
                if (job.left) throw new LargeAttachment.Cancelled();
                job.file = out;
            }
            long[] peak = new long[1];
            int[] shown = {-1};
            VideoPump.Made made = VideoPump.run(codecs, facts, attempt, out, most, () -> job.stop, permille -> {
                job.beat();
                if (permille / 10 == shown[0]) return;
                shown[0] = permille / 10;
                peak[0] = Math.max(peak[0], out.length());
                watch.at(permille / 10);
            });
            job.beat();
            long length = out.length();
            if (length > most) throw new VideoPump.Over((double) length / most);
            if (length <= 0) throw new IOException("Empty result");
            scrub(out);
            VideoRules.Facts result = codecs.check(out);
            verify(facts, result);
            job.beat();
            if (!attempt.repack && !codecs.alike(out, facts)) throw new IOException("Another picture");
            job.beat();
            int[] size = VideoRules.shown(made.width, made.height, facts.rotation);
            MediaData data = MediaData.take(out);
            return new Result(data, size[0], size[1], attempt.repack, Math.max(peak[0], length));
        } finally {
            out.delete();
        }
    }

    /** Takes the date out of what was written, and proves there is no place in it either. */
    private static void scrub(File file) throws IOException {
        try (RandomAccessFile open = new RandomAccessFile(file, "rw")) {
            if (!MediaCleaner.cleanMade(open.getChannel().map(FileChannel.MapMode.READ_WRITE, 0, open.length())))
                throw new IOException("Result not clean");
        }
    }

    /** Half a second is what the length may differ by. */
    static final long SLACK_US = 500_000;

    private static void verify(VideoRules.Facts source, VideoRules.Facts made) throws IOException {
        if (made.video == null || made.width <= 0 || made.height <= 0) throw new IOException("No picture");
        if (Math.abs(made.durationUs - source.durationUs) > SLACK_US) throw new IOException("Wrong length");
        if (differs(source.videoUs, made.videoUs)) throw new IOException("Picture cut short");
        if ((source.audio == null) != (made.audio == null)) throw new IOException("Sound missing");
        if (differs(source.audioUs, made.audioUs)) throw new IOException("Sound cut short");
    }

    private static boolean differs(long source, long made) {
        return source > 0 && made > 0 && Math.abs(made - source) > SLACK_US;
    }
}
