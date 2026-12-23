package org.messengpui.nativeapp;

import java.io.File;
import java.io.IOException;
import java.util.ArrayList;
import java.util.List;

/** One video to several chats: made once for each limit, and only for the chats that cannot take it as it is. */
public final class VideoShareTest {
    private static int assertions;
    private static final long PLAIN = LargeAttachment.PLAIN, ENCRYPTED = LargeAttachment.ENCRYPTED;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    private static File root;

    private static VideoMaker.Result result() throws IOException {
        File file = File.createTempFile("made", "", root);
        java.nio.file.Files.write(file.toPath(), new byte[100]);
        return new VideoMaker.Result(MediaData.take(file), 854, 480, false, 100);
    }

    private static final class Maker implements VideoShare.Convert {
        final List<Long> made = new ArrayList<>();
        IOException fails;
        Runnable during = () -> {};
        VideoMaker.Result last;

        @Override public VideoMaker.Result make(long limit) throws IOException {
            made.add(limit);
            during.run();
            if (fails != null) throw fails;
            return last = result();
        }
    }

    private static VideoRules.Facts facts(long seconds) { return VideoRulesTest.facts(seconds, 1920, 1080); }

    public static void main(String[] args) throws Exception {
        root = java.nio.file.Files.createTempDirectory("video-share").toFile();
        try {
            eachLimitOnce();
            held();
            refusals();
            released();
            words();
        } finally {
            root.delete();
        }
        System.out.println("VideoShareTest: " + assertions + " assertions OK");
    }

    private static void eachLimitOnce() throws Exception {
        VideoShare share = new VideoShare(facts(60), 312_000_000, false, true);
        Maker maker = new Maker();
        VideoMaker.Result plain = share.make(false, maker);
        check(share.make(false, maker) == plain && share.make(false, maker) == plain, "the same one for every chat");
        VideoMaker.Result encrypted = share.make(true, maker);
        check(encrypted != plain && share.make(true, maker) == encrypted, "and once for the other limit");
        check(maker.made.equals(java.util.Arrays.asList(PLAIN, ENCRYPTED)), "two conversions: " + maker.made);
        check(plain.data.length() == 100 && encrypted.data.length() == 100, "held while the share is");
        share.release();
        check(MediaData.held() == 0, "both let go with it");
        check(share.make(false, maker) == null && maker.made.size() == 2, "nothing is made after");
    }

    private static void held() throws Exception {
        VideoShare share = new VideoShare(facts(60), 60_000_000, true, true);
        check(!share.asItIs(false) && share.asItIs(true), "an encrypted chat takes the file, a plain one does not");
        check(share.cannot(false) == null && share.cannot(true) == null, "both can have it");
        check(!new VideoShare(facts(60), 200_000_000, false, true).asItIs(true), "one not held is never as it is");
        check(!new VideoShare(facts(60), 1000, false, true).asItIs(true), "however small");
        VideoShare unread = new VideoShare(null, 60_000_000, true, true);
        check(unread.cannot(true) == null && VideoRules.UNREADABLE.equals(unread.cannot(false)),
                "a video that cannot be read still goes where it fits");
        check(unread.said() == null, "and nothing is promised");
    }

    private static void refusals() throws Exception {
        VideoShare share = new VideoShare(facts(600), 312_000_000, false, true);
        check(share.cannot(false).contains("too long") && share.cannot(true) == null, "too long for one kind of chat");
        Maker maker = new Maker();
        maker.fails = new VideoRules.Refused(VideoRules.FAILED);
        for (int i = 0; i < 2; i++) {
            boolean told = false;
            try { share.make(true, maker); }
            catch (VideoRules.Refused no) { told = VideoRules.FAILED.equals(no.getMessage()); }
            check(told, "told each time");
        }
        check(maker.made.size() == 1, "but tried once");
        check(VideoRules.FAILED.equals(share.cannot(true)), "and the next chat is told at once");
        maker = new Maker();
        maker.fails = new LargeAttachment.Cancelled();
        VideoShare again = new VideoShare(facts(60), 312_000_000, false, true);
        try { again.make(true, maker); }
        catch (LargeAttachment.Cancelled expected) { /* Given up. */ }
        maker.fails = null;
        check(again.make(true, maker) != null && maker.made.size() == 2, "one given up may be asked for again");
        again.release();
    }

    private static void released() throws Exception {
        VideoShare share = new VideoShare(facts(60), 312_000_000, false, true);
        Maker maker = new Maker();
        maker.during = share::release;
        check(share.make(true, maker) == null, "released while it was made");
        check(maker.last.data.share() == null && MediaData.held() == 0, "so it is let go at once");
    }

    private static void words() {
        VideoShare large = new VideoShare(facts(60), 312_000_000, false, true);
        String said = large.said();
        check(said.equals("Will be made smaller to 1280 \u00d7 720 from 312 MB."), "one size for both: " + said);
        VideoShare longer = new VideoShare(facts(240), 312_000_000, false, true);
        said = longer.said();
        check(said.equals("Will be made smaller to 1280 \u00d7 720 from 312 MB. For chats without end-to-end encryption: "
                + "will be made smaller to 854 \u00d7 480 from 312 MB."), "each its own: " + said);
        VideoShare held = new VideoShare(facts(60), 60_000_000, true, true);
        check(held.said().equals("For chats without end-to-end encryption: will be made smaller to 1280 \u00d7 720 from "
                + "60 MB."), "only plain chats: " + held.said());
        check(new VideoShare(facts(60), 1_000_000, true, true).said() == null, "nothing to say");
        VideoShare endless = new VideoShare(facts(600), 312_000_000, false, true);
        check(endless.said().equals("Will be made smaller to 854 \u00d7 480 from 312 MB."), "one kind only: " + endless.said());
    }
}
