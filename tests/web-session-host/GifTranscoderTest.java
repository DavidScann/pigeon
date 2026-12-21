package org.messengpui.nativeapp;

/** The planning rules of the GIF converter. The encoder itself needs a device and is not run here. */
public final class GifTranscoderTest {
    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    private static byte[] header(String signature) {
        byte[] data = new byte[32];
        for (int i = 0; i < signature.length(); i++) data[i] = (byte) signature.charAt(i);
        return data;
    }

    public static void main(String[] args) {
        check(GifTranscoder.isGif(header("GIF89a")) && GifTranscoder.isGif(header("GIF87a")), "both GIF signatures");
        check(!GifTranscoder.isGif(header("GIF90a")) && !GifTranscoder.isGif(header("RIFF")) && !GifTranscoder.isGif(new byte[3])
                && !GifTranscoder.isGif(null), "other bytes are not a GIF");
        byte[] canvas = header("GIF89a");
        check(!GifTranscoder.supportedCanvas(canvas), "empty GIF canvas");
        canvas[7] = canvas[9] = 8;
        check(GifTranscoder.supportedCanvas(canvas), "2048 square canvas");
        canvas[8] = 1;
        check(!GifTranscoder.supportedCanvas(canvas), "oversize pixel count");
        canvas[7] = (byte)255;
        canvas[9] = 0;
        check(!GifTranscoder.supportedCanvas(canvas), "overlong edge");

        int[] big = GifTranscoder.fit(1920, 1080);
        check(big[0] == 480 && big[1] == 270, "long edge 480: " + big[0] + "x" + big[1]);
        int[] tall = GifTranscoder.fit(300, 900);
        check(tall[0] == 160 && tall[1] == 480, "portrait keeps ratio: " + tall[0] + "x" + tall[1]);
        int[] small = GifTranscoder.fit(101, 51);
        check(small[0] == 100 && small[1] == 50, "never enlarged, rounded down to even: " + small[0] + "x" + small[1]);
        int[] odd = GifTranscoder.fit(481, 361);
        check(odd[0] % 2 == 0 && odd[1] % 2 == 0 && odd[0] <= 480, "always even and within the edge");
        int[] sliver = GifTranscoder.fit(1, 1);
        check(sliver[0] == 2 && sliver[1] == 2, "at least 2 pixels");
        check(GifTranscoder.fit(0, 10) == null && GifTranscoder.fit(10, -1) == null, "empty sizes refused");

        check(GifTranscoder.FPS >= 10 && GifTranscoder.FPS <= 25 && GifTranscoder.BITRATE == 1_000_000
                && GifTranscoder.MAX_EDGE == 480 && GifTranscoder.TIMEOUT_MS == 15_000, "the stated limits");
        check(GifTranscoder.frameCount(2000) == 30 && GifTranscoder.frameCount(0) == 15 && GifTranscoder.frameCount(1) == 2, "frame counts");
        check(GifTranscoder.frameCount(GifTranscoder.MAX_DURATION_MS) == 300, "longest clip is 300 frames");

        check(GifTranscoder.frameTimeUs(0) == 0 && GifTranscoder.frameTimeUs(15) == 1_000_000L, "frame clock at the frame rate");
        for (int duration=0; duration<=GifTranscoder.MAX_DURATION_MS; duration++) {
            long end = GifTranscoder.endTimeUs(duration);
            check(end == (duration==0 ? 1000L : duration)*1000L, "exact end time for every clip duration");
            long previous = -1;
            for (int frame=0; frame<GifTranscoder.frameCount(duration); frame++) {
                long time = GifTranscoder.sampleTimeUs(frame, duration);
                check(time > previous && time < end, "every frame precedes the end marker");
                previous = time;
            }
        }
        long last = -1;
        for (int i = 0; i < 300; i++) {
            long t = GifTranscoder.frameTimeUs(i);
            check(t > last, "frame times strictly increase");
            last = t;
        }
        check(GifTranscoder.movieTimeMs(0, 1000) == 0 && GifTranscoder.movieTimeMs(7, 1000) == 466, "sample point inside the GIF");
        check(GifTranscoder.movieTimeMs(29, 1000) == 999 && GifTranscoder.movieTimeMs(500, 1000) == 999, "never past the last millisecond");
        check(GifTranscoder.movieTimeMs(4, 0) == 0, "a still image stays at 0");

        System.out.println("GifTranscoderTest passed");
    }
}
