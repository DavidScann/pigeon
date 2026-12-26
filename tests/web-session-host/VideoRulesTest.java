package org.messengpui.nativeapp;

import java.util.List;

/** Which videos are converted, to what, and what is said. */
public final class VideoRulesTest {
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    public static void main(String[] args) throws Exception {
        which();
        sizes();
        rates();
        sound();
        ways();
        lengths();
        pace();
        words();
        scenes();
        System.out.println("VideoRulesTest: " + assertions + " assertions OK");
    }

    private static final long PLAIN = LargeAttachment.PLAIN, ENCRYPTED = LargeAttachment.ENCRYPTED;

    private static void scenes() {
        int[] scene = new int[256], near = new int[256], noise = new int[256], black = new int[256], bright = new int[256],
                moved = new int[256];
        java.util.Random random = new java.util.Random(7);
        for (int y = 0; y < 16; y++) for (int x = 0; x < 16; x++) {
            int i = 16 * y + x, value = 20 + 8 * x + 5 * y;
            scene[i] = 0xff000000 | value << 16 | value / 2 << 8 | 255 - value;
            near[i] = 0xff000000 | value + 6 << 16 | value / 2 + 4 << 8 | 251 - value;
            moved[i] = 0xff000000 | value + 8 << 16 | value / 2 + 4 << 8 | 247 - value;
            bright[i] = 0xff000000 | Math.min(255, value * 2) << 16 | value << 8 | 255 - value / 2;
            int gray = random.nextInt(256);
            noise[i] = 0xff000000 | gray << 16 | gray << 8 | gray;
            black[i] = 0xff000000;
        }
        check(VideoRules.alike(scene, near, false) && VideoRules.alike(scene, moved, false), "compressed, or a moment on");
        check(!VideoRules.alike(scene, noise, false) && !VideoRules.alike(scene, noise, true), "noise");
        check(!VideoRules.alike(scene, black, false) && !VideoRules.alike(scene, black, true), "nothing");
        check(!VideoRules.alike(scene, null, false), "not drawn at all");
        check(VideoRules.alike(black, black, false), "a dark scene");
        check(VideoRules.alike(scene, bright, true), "other colours, same scene");
    }

    private static void which() {
        check(!VideoRules.wants("video/mp4", "a.mp4", PLAIN, PLAIN, false), "an MP4 at the limit goes as it is");
        check(!VideoRules.wants("video/mp4", "a.mp4", VideoRules.LIGHT_BYTES, PLAIN, true),
                "a light one picked as a video goes as it is");
        check(VideoRules.wants("video/mp4", "a.mp4", VideoRules.LIGHT_BYTES + 1, ENCRYPTED, true),
                "a heavy one is looked at, however much the chat takes");
        check(!VideoRules.wants("video/mp4", "a.mp4", ENCRYPTED, ENCRYPTED, false), "but not one sent as a file");
        check(VideoRules.wants("video/mp4", "a.mp4", PLAIN + 1, PLAIN, false), "one byte over is converted");
        check(!VideoRules.wants("video/mp4", "a.mp4", PLAIN + 1, ENCRYPTED, false), "each chat has its own limit");
        for (String type : new String[] {"video/quicktime", "video/3gpp", "video/webm", "video/x-matroska"}) {
            check(VideoRules.wants(type, "a", 1000, PLAIN, true), type + " picked as a video is converted");
            check(!VideoRules.wants(type, "a", 1000, PLAIN, false), type + " sent as a file goes as it did");
            check(VideoRules.wants(type, "a", PLAIN + 1, PLAIN, false), type + " over the limit is converted");
        }
        check(VideoRules.wants("application/octet-stream", "Clip.MKV", PLAIN + 1, PLAIN, false), "told by its name");
        check(!VideoRules.wants("application/pdf", "clip.mp4", PLAIN + 1, PLAIN, true), "a stated type wins");
        check(!VideoRules.wants("image/gif", "a.gif", PLAIN + 1, PLAIN, true), "a picture is no video");
        check(!VideoRules.wants(null, "notes.txt", PLAIN + 1, PLAIN, true), "nor is a text");
        check(!VideoRules.wants("video/mp4", "a.mp4", -1, PLAIN, false), "an unknown size is not over");
        check("holiday.mp4".equals(VideoRules.name("holiday.MOV")), "the name ends in mp4");
        check("v1.2 final.mp4".equals(VideoRules.name("v1.2 final")), "a dot in a name is kept");
        check("a.b.mp4".equals(VideoRules.name("a.b.webm")), "only the end goes");
    }

    private static void sizes() {
        check(same(VideoRules.fit(3840, 2160, 1280), 1280, 720), "4K at most 1280");
        check(same(VideoRules.fit(1920, 1080, 854), 854, 480), "then 854");
        check(same(VideoRules.fit(1080, 1920, 1280), 720, 1280), "upright stays upright");
        check(same(VideoRules.fit(640, 480, 1280), 640, 480), "never larger");
        int[] odd = VideoRules.fit(1279, 721, 854);
        check(odd[0] % 2 == 0 && odd[1] % 2 == 0, "even sides");
        check(same(VideoRules.fit(4000, 2, 1280), 1280, 2), "never nothing");
        check(same(VideoRules.shown(1280, 720, 90), 720, 1280), "shown turned");
        check(same(VideoRules.shown(1280, 720, 180), 1280, 720), "half a turn keeps the shape");
        check(same(VideoRules.shown(1280, 720, -90), 720, 1280), "either way round");
    }

    private static boolean same(int[] size, int width, int height) { return size[0] == width && size[1] == height; }

    static VideoRules.Facts facts(long seconds, int width, int height) {
        VideoRules.Facts facts = new VideoRules.Facts();
        facts.bytes = 300_000_000;
        facts.durationUs = facts.videoUs = facts.audioUs = seconds * 1_000_000;
        facts.video = "video/avc";
        facts.audio = "audio/mp4a-latm";
        facts.width = width;
        facts.height = height;
        facts.fps = 30;
        facts.videoBps = 17_000_000;
        facts.audioBps = 128_000;
        facts.channels = 2;
        return facts;
    }

    private static List<VideoRules.Attempt> plan(VideoRules.Facts facts, long limit) throws Exception {
        return VideoRules.plan(facts, limit, true);
    }

    private static String refused(VideoRules.Facts facts, long limit, boolean toneMaps) {
        try { VideoRules.plan(facts, limit, toneMaps); }
        catch (VideoRules.Refused no) { return no.getMessage(); }
        return null;
    }

    private static void rates() throws Exception {
        for (long seconds : new long[] {5, 30, 60, 180, 400}) {
            for (long limit : new long[] {PLAIN, ENCRYPTED}) {
                for (VideoRules.Attempt one : plan(facts(seconds, 1920, 1080), limit)) {
                    long bytes = (one.videoBps + (long) (one.audioBps == 0 ? 128_000 : one.audioBps)) * seconds / 8;
                    check(bytes <= limit * 92 / 100, "fits with room for the container: " + seconds + "s " + limit);
                    check(one.videoBps >= VideoRules.floor(new int[] {one.width, one.height}), "never under the floor");
                    check(one.videoBps <= 3_500_000, "never wasteful");
                    check(one.fps == 30, "the frame rate kept");
                }
            }
        }
        List<VideoRules.Attempt> minute = plan(facts(60, 1920, 1080), PLAIN);
        check(minute.size() == 2 && minute.get(0).width == 1280 && minute.get(1).width == 854, "1280 first, then 854");
        check(minute.get(1).videoBps < minute.get(0).videoBps, "and lower the second time");
        List<VideoRules.Attempt> longer = plan(facts(240, 1920, 1080), PLAIN);
        check(longer.get(0).width == 854 && longer.size() == 2 && longer.get(1).width == 854
                && longer.get(1).videoBps < longer.get(0).videoBps, "no 1280 where the rate would be too low");
        VideoRules.Facts fast = facts(30, 1920, 1080);
        fast.fps = 120;
        check(plan(fast, PLAIN).get(0).fps == 30, "up to 30 a second");
        fast.fps = 23.976f;
        check(plan(fast, PLAIN).get(0).fps == 24, "a slower rate kept");
        fast.fps = 0;
        check(plan(fast, PLAIN).get(0).fps == 30, "unknown is 30");
        VideoRules.Facts thin = facts(10, 1280, 720);
        thin.videoBps = 2_000_000;
        check(plan(thin, ENCRYPTED).get(0).videoBps <= 2_200_000, "not many more bits than the source had");
        thin.video = "video/hevc";
        check(plan(thin, ENCRYPTED).get(0).videoBps == 3_200_000, "H.264 gets more than H.265 had");
    }

    private static void sound() throws Exception {
        VideoRules.Facts facts = facts(60, 1920, 1080);
        check(plan(facts, PLAIN).get(0).audioBps == 0, "AAC at an ordinary rate is copied");
        facts.audioBps = 320_000;
        check(plan(facts, PLAIN).get(0).audioBps == 128_000, "a high rate is encoded again");
        facts.audioBps = 0;
        check(plan(facts, PLAIN).get(0).audioBps == 128_000, "so is an unknown one");
        facts.audioBps = 128_000;
        facts.channels = 6;
        check(plan(facts, PLAIN).get(0).audioBps == 128_000, "and more than two channels");
        facts.channels = 2;
        facts.audio = "audio/opus";
        check(plan(facts, PLAIN).get(0).audioBps == 128_000, "and another codec");
        VideoRules.Facts tight = facts(420, 1920, 1080);
        check(plan(tight, PLAIN).get(0).audioBps == 64_000, "a tight fit takes the sound down first");
        VideoRules.Facts silent = facts(60, 1920, 1080);
        silent.audio = null;
        check(plan(silent, PLAIN).get(0).audioBps == 0, "no sound, nothing for it");
        check(plan(silent, PLAIN).get(0).videoBps > plan(facts(60, 1920, 1080), PLAIN).get(0).videoBps,
                "and the picture has the bits");
    }

    private static void ways() throws Exception {
        VideoRules.Facts mov = facts(30, 1920, 1080);
        mov.bytes = 9_000_000;
        List<VideoRules.Attempt> ways = plan(mov, PLAIN);
        check(ways.get(0).repack && !ways.get(1).repack, "only the container is wrong: moved, else encoded");
        mov.video = "video/hevc";
        check(plan(mov, PLAIN).get(0).repack, "H.265 too");
        mov.audio = null;
        check(plan(mov, PLAIN).get(0).repack, "also without sound");
        mov.audio = "audio/opus";
        check(!plan(mov, PLAIN).get(0).repack, "another sound is not moved as it is");
        mov.audio = "audio/mp4a-latm";
        mov.video = "video/x-vnd.on2.vp9";
        check(!plan(mov, PLAIN).get(0).repack, "nor another picture");
        mov.video = "video/avc";
        mov.bytes = PLAIN;
        check(!plan(mov, PLAIN).get(0).repack, "nor one with no room for the container");
        mov.bytes = 9_000_000;
        mov.hdr = true;
        ways = plan(mov, PLAIN);
        check(!ways.get(0).repack && ways.get(0).toneMap, "HDR is brought to normal colour");
        check(VideoRules.NO_HDR.equals(refused(mov, PLAIN, false)), "or refused");
        mov.hdr = false;
        check(!plan(mov, PLAIN).get(1).toneMap, "normal colour is left alone");
        check(VideoRules.plan(mov, PLAIN, false).get(0).repack, "an old Android still moves streams");
        // A minute of 4K that an encrypted chat would take whole.
        VideoRules.Facts heavy = facts(60, 3840, 2160);
        heavy.bytes = 90_000_000;
        ways = plan(heavy, ENCRYPTED);
        check(!ways.get(0).repack && ways.get(0).width == 1280 && ways.get(0).videoBps == 3_500_000,
                "made smaller, since that is sooner there");
        check(ways.get(ways.size() - 1).repack && ways.size() == 3, "as it is, should every other way fail");
        VideoRules.Facts slim = facts(60, 1280, 720);
        slim.bytes = 20_000_000;
        slim.videoBps = 2_600_000;
        check(plan(slim, ENCRYPTED).get(0).repack, "not one that would stay about as heavy");
    }

    private static void lengths() {
        String plain = refused(facts(600, 1920, 1080), PLAIN, true);
        check(plain != null && plain.contains("about 7 minutes"), "too long says how long would do: " + plain);
        check(refused(facts(600, 1920, 1080), ENCRYPTED, true) == null, "which is more where more is taken");
        check(VideoRules.minutes(ENCRYPTED) == 28, "for an encrypted chat: " + VideoRules.minutes(ENCRYPTED));
        check(refused(facts(VideoRules.minutes(PLAIN) * 60, 1920, 1080), PLAIN, true) == null,
                "the length said is one that works");
        check(refused(facts(31 * 60, 320, 240), ENCRYPTED, true) != null, "never over half an hour");
        VideoRules.Facts huge = facts(60, 1920, 1080);
        huge.bytes = VideoRules.SOURCE_BYTES + 1;
        check(VideoRules.HUGE.equals(refused(huge, PLAIN, true)), "nor over four gigabytes");
        VideoRules.Facts bad = facts(60, 1920, 1080);
        bad.video = null;
        check(VideoRules.UNREADABLE.equals(refused(bad, PLAIN, true)), "no picture");
        bad = facts(0, 1920, 1080);
        check(VideoRules.UNREADABLE.equals(refused(bad, PLAIN, true)), "no length");
        bad = facts(60, 0, 1080);
        check(VideoRules.UNREADABLE.equals(refused(bad, PLAIN, true)), "no size");
    }

    private static int kept(int fps, int sourceFps, int frames) {
        VideoRules.Pace pace = new VideoRules.Pace(fps);
        int kept = 0;
        for (int i = 0; i < frames; i++) if (pace.keep(i * 1_000_000L / sourceFps)) kept++;
        return kept;
    }

    private static void pace() {
        check(kept(30, 30, 3000) == 3000, "every frame of 30");
        check(kept(30, 60, 600) == 300, "half of 60");
        check(kept(30, 120, 1200) == 300, "a quarter of 120");
        check(Math.abs(kept(30, 50, 500) - 300) <= 2, "three in five of 50: " + kept(30, 50, 500));
        check(kept(24, 24, 240) == 240, "every frame of 24");
        VideoRules.Pace ntsc = new VideoRules.Pace(30);
        int kept = 0;
        for (int i = 0; i < 30_000; i++) if (ntsc.keep(i * 1001L * 1000 / 30)) kept++;
        check(kept >= 29_950, "29.97 loses almost none: " + kept);
        VideoRules.Pace uneven = new VideoRules.Pace(30);
        check(uneven.keep(0) && !uneven.keep(0) && uneven.keep(500_000) && !uneven.keep(400_000)
                && uneven.keep(533_333), "gaps kept, nothing out of order");
    }

    private static void words() {
        check("Made smaller to 1280 \u00d7 720 from 312 MB.".equals(VideoRules.said(false, 1280, 720, 312_000_000)),
                "the question");
        VideoRules.Facts facts = facts(60, 1920, 1080);
        facts.rotation = 90;
        String upright = VideoRules.expected(facts, new VideoRules.Attempt(false, 1280, 720, 1, 30, 0, false),
                312_000_000, 100_000_000);
        check(upright.contains("720 \u00d7 1280"), "as it is shown: " + upright);
        check("Will be made into an MP4 from 2 MB.".equals(VideoRules.expected(facts,
                new VideoRules.Attempt(false, 1280, 720, 1, 30, 0, false), 2_000_000, 25_000_000)), "fits, wrong format");
        check("Made into an MP4 from 20 MB.".equals(VideoRules.said(true, 0, 0, 20_000_000)), "moved");
    }
}
