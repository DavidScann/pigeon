package org.messengpui.nativeapp;

import java.io.IOException;
import java.util.ArrayList;
import java.util.List;

/**
 * Which videos are made smaller or given another container, to what size and bit rate, and what is said about it.
 * No Android types, host-tested.
 *
 * <p>A video that could be sent as it is never comes here: see {@link #wants}.
 *
 * <p>Implementation choices: every number here. Messenger's own sizes and rates are not known to us.
 */
final class VideoRules {
    /** The longest a source may be, and the most it may weigh. */
    static final long SOURCE_US = 30L * 60 * 1_000_000, SOURCE_BYTES = 4L * 1000 * 1000 * 1000;
    /** How much a camera app is asked to stop at. More than any chat takes, since it is made smaller. */
    static final long CAPTURE_BYTES = 500L * 1000 * 1000;
    static final int EDGE = 1280, SMALL_EDGE = 854, FPS = 30;
    static final int AUDIO_BPS = 128_000, LOW_AUDIO_BPS = 64_000;
    /** Sound above this is encoded again rather than copied. */
    static final int COPY_AUDIO_BPS = 192_000;
    /** How much of the limit is aimed at, which leaves room for the container and an encoder that runs over. */
    static final double FILL = 0.90;
    /** At 1280 x 720 and at 854 x 480: under this a picture of that size is worthless, and above that nothing is gained. */
    static final int HD_FLOOR = 1_200_000, SD_FLOOR = 350_000, HD_MOST = 3_500_000;
    /** A picked video up to this goes as it is: the upload is short, and making it smaller would take as long. */
    static final long LIGHT_BYTES = 10L * 1000 * 1000;
    /** A heavier one that its chat would take is made smaller only when no more than this much of it is left. */
    static final double WORTH = 0.7;
    private static final long HD_PIXELS = 1280 * 720, SD_PIXELS = 854 * 480;
    private static final int LEAST = 100_000;

    static final String MP4 = "video/mp4", AVC = "video/avc", HEVC = "video/hevc", AAC = "audio/mp4a-latm";

    /** A refusal whose words may be shown: they name no file. */
    static class Refused extends IOException {
        private static final long serialVersionUID = 1L;
        Refused(String words) { super(words); }
    }

    /** The decoder says the picture is high dynamic range, which the file did not. */
    static final class Hdr extends IOException { private static final long serialVersionUID = 1L; }

    static final String UNREADABLE = "Android can\u2019t read this video, so it wasn\u2019t sent";
    static final String FAILED = "This phone couldn\u2019t convert this video, so it wasn\u2019t sent";
    static final String NO_HDR = "This video is HDR, and this phone can\u2019t bring it to normal colour, so it "
            + "wasn\u2019t sent";
    static final String TOO_BIG = "This video couldn\u2019t be made small enough, so it wasn\u2019t sent";
    static final String HUGE = "Videos over " + SOURCE_BYTES / 1_000_000_000 + " GB can\u2019t be made smaller here";

    /** What is known of a video. Zero stands for unknown in the numbers that say so. */
    static final class Facts {
        long bytes, durationUs;
        /** The length of the picture and of the sound tracks, or 0. */
        long videoUs, audioUs;
        /** Codec types; {@code audio} is null for a silent video, {@code video} for no picture. */
        String video, audio;
        /** As coded, before {@code rotation}. */
        int width, height, rotation;
        /** Frames a second, or 0. */
        float fps;
        /** Bits a second, or 0. */
        int videoBps, audioBps;
        int channels;
        boolean hdr;
    }

    /** One way to try. */
    static final class Attempt {
        /** The streams are moved into an MP4 as they are. */
        final boolean repack;
        /** As coded. Zero for a repack. */
        final int width, height, videoBps, fps;
        /** Zero when the sound is copied, or there is none. */
        final int audioBps;
        final boolean toneMap;

        Attempt(boolean repack, int width, int height, int videoBps, int fps, int audioBps, boolean toneMap) {
            this.repack = repack;
            this.width = width;
            this.height = height;
            this.videoBps = videoBps;
            this.fps = fps;
            this.audioBps = audioBps;
            this.toneMap = toneMap;
        }
    }

    private VideoRules() {}

    /** Whether a file is a video, by the type a provider states or, where it states none, by its name. */
    static boolean isVideo(String mime, String name) {
        if (mime != null && mime.startsWith("video/")) return true;
        if (mime != null && !"application/octet-stream".equals(mime) || name == null) return false;
        String end = name.toLowerCase(java.util.Locale.ROOT);
        for (String known : new String[] {".mp4", ".m4v", ".mov", ".3gp", ".3gpp", ".webm", ".mkv"})
            if (end.endsWith(known)) return true;
        return false;
    }

    /**
     * Whether a video is not sent as it is: one over {@code limit}, or one picked as a video in a container that
     * is not sent as a video, or heavy enough that a smaller one is sooner there. {@link #plan} then looks whether
     * it would be much smaller. One sent as a file goes as it is.
     *
     * @param size in bytes, or -1 when unknown, which is taken as within the limit
     */
    static boolean wants(String mime, String name, long size, long limit, boolean asVideo) {
        return isVideo(mime, name) && (size > limit || asVideo && (!MP4.equals(mime) || size > LIGHT_BYTES));
    }

    /** The name of the MP4 made from a file of this name. */
    static String name(String title) {
        int dot = title.lastIndexOf('.');
        String base = dot > 0 && title.length() - dot <= 5 ? title.substring(0, dot) : title;
        return base + ".mp4";
    }

    /** The size of the picture with its longest side at most {@code edge}, never larger, both sides even. */
    static int[] fit(int width, int height, int edge) {
        double scale = Math.min(1.0, (double) edge / Math.max(width, height));
        return new int[] {even(width * scale), even(height * scale)};
    }

    private static int even(double side) { return Math.max(2, (int) Math.round(side / 2) * 2); }

    static int floor(int[] size) {
        long pixels = (long) size[0] * size[1];
        long floor = Math.max(size[0], size[1]) > SMALL_EDGE ? HD_FLOOR * pixels / HD_PIXELS
                : SD_FLOOR * pixels / SD_PIXELS;
        return (int) Math.max(LEAST, Math.min(floor, HD_MOST));
    }

    private static int most(int[] size, Facts facts) {
        long pixels = (long) size[0] * size[1];
        long most = Math.max(500_000, Math.min(HD_MOST * 2L, HD_MOST * pixels / HD_PIXELS));
        if (facts.videoBps > 0) {
            // H.264 needs more bits than the newer codecs for the same picture, and no more than H.264 itself had.
            double more = AVC.equals(facts.video) ? 1.1 : 1.6;
            most = Math.min(most, Math.max(floor(size), (long) (facts.videoBps * more)));
        }
        return (int) Math.max(floor(size), most);
    }

    /** Bits a second that fit {@code limit} bytes in {@code durationUs}, for picture and sound together. */
    static long budget(long limit, long durationUs) {
        return (long) (limit * 8 * FILL / (durationUs / 1_000_000.0));
    }

    /** How many whole minutes of video can be made small enough for a chat that takes {@code limit}. */
    static long minutes(long limit) {
        long seconds = (long) (limit * 8 * FILL) / (SD_FLOOR + LOW_AUDIO_BPS);
        return Math.max(1, Math.min(seconds, SOURCE_US / 1_000_000) / 60);
    }

    static String tooLong(long limit) {
        return "This video is too long. Here videos of up to about " + minutes(limit)
                + " minutes can be made small enough to send";
    }

    /**
     * The ways to try for a chat that takes {@code limit} bytes, the best first.
     *
     * @param toneMaps whether this Android can bring high dynamic range to normal colour
     * @throws Refused when nothing would give a video worth sending
     */
    static List<Attempt> plan(Facts facts, long limit, boolean toneMaps) throws Refused {
        if (facts.video == null || facts.width <= 0 || facts.height <= 0 || facts.durationUs <= 0)
            throw new Refused(UNREADABLE);
        if (facts.bytes > SOURCE_BYTES) throw new Refused(HUGE);
        if (facts.durationUs > SOURCE_US) throw new Refused(tooLong(limit));
        List<Attempt> attempts = new ArrayList<>(3);
        // Only the container is wrong, and it is small enough as it is.
        if (!facts.hdr && (AVC.equals(facts.video) || HEVC.equals(facts.video))
                && (facts.audio == null || AAC.equals(facts.audio)) && facts.bytes > 0 && facts.bytes <= limit * 0.98)
            attempts.add(new Attempt(true, 0, 0, 0, 0, 0, false));
        boolean fits = !attempts.isEmpty();
        if (facts.hdr && !toneMaps) {
            if (attempts.isEmpty()) throw new Refused(NO_HDR);
            return attempts;
        }
        long budget = budget(limit, facts.durationUs);
        boolean copy = AAC.equals(facts.audio) && facts.audioBps > 0 && facts.audioBps <= COPY_AUDIO_BPS
                && facts.channels >= 1 && facts.channels <= 2;
        int sound = facts.audio == null ? 0 : copy ? facts.audioBps : AUDIO_BPS;
        int[] small = fit(facts.width, facts.height, SMALL_EDGE);
        // A tight fit takes the sound down before the picture.
        if (facts.audio != null && budget - sound < floor(small) && sound > LOW_AUDIO_BPS) {
            copy = false;
            sound = LOW_AUDIO_BPS;
        }
        int encodeSound = copy || facts.audio == null ? 0 : sound;
        long picture = budget - sound;
        int fps = facts.fps >= 1 ? Math.min(FPS, Math.round(facts.fps)) : FPS;
        int[] large = fit(facts.width, facts.height, EDGE);
        boolean hd = Math.max(large[0], large[1]) > SMALL_EDGE && picture >= floor(large);
        if (hd) add(attempts, large, (int) Math.min(picture, most(large, facts)), fps, encodeSound, facts.hdr);
        if (picture >= floor(small)) {
            int rate = (int) Math.min(picture, most(small, facts));
            // After a larger size that ran over or failed, aim lower.
            if (hd) rate = (int) Math.max(floor(small), Math.min(rate, picture * 3 / 4));
            add(attempts, small, rate, fps, encodeSound, facts.hdr);
            int lower = rate * 7 / 10;
            if (!hd && lower >= floor(small)) add(attempts, small, lower, fps, encodeSound, facts.hdr);
        }
        if (attempts.isEmpty()) throw new Refused(tooLong(limit));
        if (fits && attempts.size() > 1 && facts.bytes > LIGHT_BYTES) {
            Attempt smaller = attempts.get(1);
            double left = (smaller.videoBps + (double) sound) * facts.durationUs / 8e6;
            // As it is remains the last way, should this phone fail to make it smaller.
            if (left <= facts.bytes * WORTH) attempts.add(attempts.remove(0));
        }
        return attempts;
    }

    /**
     * {@code next} at a rate that would have fitted, after {@code ran} came to {@code times} what it may weigh.
     * Null when the picture would be worthless.
     */
    static Attempt leaner(Attempt next, Attempt ran, double times) {
        int rate = (int) Math.min(next.videoBps, ran.videoBps * 0.93 / times);
        if (rate < floor(new int[] {next.width, next.height})) return null;
        return new Attempt(false, next.width, next.height, rate, next.fps, next.audioBps, next.toneMap);
    }

    private static void add(List<Attempt> attempts, int[] size, int rate, int fps, int sound, boolean hdr) {
        attempts.add(new Attempt(false, size[0], size[1], rate, fps, sound, hdr));
    }

    /** Which frames stay when there are more than {@code fps} a second. */
    static final class Pace {
        private final long step;
        private long due = Long.MIN_VALUE, last = Long.MIN_VALUE;

        Pace(int fps) { step = 1_000_000L / Math.max(1, fps); }

        /** Frames come in the order they are shown. One that is not later than the last is left out. */
        boolean keep(long timeUs) {
            if (timeUs <= last || due != Long.MIN_VALUE && timeUs < due - step / 8) return false;
            due = due == Long.MIN_VALUE ? timeUs + step : due + step;
            if (due <= timeUs) due = timeUs + step;
            last = timeUs;
            return true;
        }
    }

    /**
     * Whether two small pictures, of the same moment of a video and of what was made from it, are the same scene.
     * Compression and a few frames of movement pass; noise, stripes and another picture do not.
     *
     * @param after null when Android cannot draw what was made
     * @param recoloured whether the colours were brought to another range on the way
     */
    static boolean alike(int[] before, int[] after, boolean recoloured) {
        if (after == null || after.length != before.length) return false;
        double apart = 0, meanA = 0, meanB = 0;
        int n = before.length;
        double[] a = new double[n], b = new double[n];
        for (int i = 0; i < n; i++) {
            for (int shift = 0; shift <= 16; shift += 8) {
                int one = before[i] >> shift & 255, other = after[i] >> shift & 255;
                apart += Math.abs(one - other) / 3.0 / n;
                a[i] += one / 3.0;
                b[i] += other / 3.0;
            }
            meanA += a[i] / n;
            meanB += b[i] / n;
        }
        double both = 0, alone = 0, other = 0;
        for (int i = 0; i < n; i++) {
            both += (a[i] - meanA) * (b[i] - meanB);
            alone += (a[i] - meanA) * (a[i] - meanA);
            other += (b[i] - meanB) * (b[i] - meanB);
        }
        // Two flat pictures have no shape to compare.
        double shape = alone < 1 || other < 1 ? 0 : both / Math.sqrt(alone * other);
        return apart <= 16 || shape >= 0.6 && (recoloured || apart <= 48);
    }

    /** The size a video has on screen. */
    static int[] shown(int width, int height, int rotation) {
        return (rotation % 180 + 180) % 180 == 90 ? new int[] {height, width} : new int[] {width, height};
    }

    static String megabytes(long bytes) { return Math.max(1, (bytes + 500_000) / 1_000_000) + " MB"; }

    /** What the question says, with the size as it is shown. */
    static String said(boolean repacked, int width, int height, long from) {
        return repacked ? "Made into an MP4 from " + megabytes(from) + "."
                : "Made smaller to " + width + " \u00d7 " + height + " from " + megabytes(from) + ".";
    }

    /** The same before it is made, from the first way that will be tried. */
    static String expected(Facts facts, Attempt first, long from, long limit) {
        // A light one is converted for its format alone.
        if (first.repack || from <= Math.min(limit, LIGHT_BYTES)) return "Will be made into an MP4 from " + megabytes(from) + ".";
        int[] size = shown(first.width, first.height, facts.rotation);
        return "Will be made smaller to " + size[0] + " \u00d7 " + size[1] + " from " + megabytes(from) + ".";
    }
}
