package org.messengpui.nativeapp;

/**
 * Host checks for the pure voice-note rules: the mime choice by API level, the cache file names, the
 * elapsed-time formatting and cap, and the start/stop state machine. No Android runtime is touched, so
 * these run on a plain JVM.
 */
public final class VoiceRecorderTest {
    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    public static void main(String[] args) {
        // The cap is five minutes, and elapsed is clamped into it.
        check(VoiceRecorder.MAX_MILLIS == 5 * 60 * 1000L, "the cap is five minutes");
        check(VoiceRecorder.cap(-1) == 0, "negative elapsed clamps to zero");
        check(VoiceRecorder.cap(1500) == 1500, "elapsed within the cap is unchanged");
        check(VoiceRecorder.cap(VoiceRecorder.MAX_MILLIS) == VoiceRecorder.MAX_MILLIS, "the cap itself is kept");
        check(VoiceRecorder.cap(VoiceRecorder.MAX_MILLIS + 90_000) == VoiceRecorder.MAX_MILLIS, "a late tick never passes the cap");

        // Elapsed reads as m:ss.
        check(VoiceRecorder.elapsed(0).equals("0:00"), "zero reads 0:00, got " + VoiceRecorder.elapsed(0));
        check(VoiceRecorder.elapsed(7_400).equals("0:07"), "7.4s reads 0:07, got " + VoiceRecorder.elapsed(7_400));
        check(VoiceRecorder.elapsed(59_999).equals("0:59"), "59.999s reads 0:59, got " + VoiceRecorder.elapsed(59_999));
        check(VoiceRecorder.elapsed(60_000).equals("1:00"), "60s reads 1:00, got " + VoiceRecorder.elapsed(60_000));
        check(VoiceRecorder.elapsed(65_000).equals("1:05"), "65s reads 1:05, got " + VoiceRecorder.elapsed(65_000));
        check(VoiceRecorder.elapsed(VoiceRecorder.MAX_MILLIS).equals("5:00"), "the cap reads 5:00, got " + VoiceRecorder.elapsed(VoiceRecorder.MAX_MILLIS));
        check(VoiceRecorder.elapsed(-5).equals("0:00"), "a negative reads 0:00");

        // Opus in OGG needs API 29; anything older records AAC in MP4. The boundary is exact.
        check(!VoiceRecorder.opusForSdk(26) && !VoiceRecorder.opusForSdk(28), "pre-29 is not Opus");
        check(VoiceRecorder.opusForSdk(29) && VoiceRecorder.opusForSdk(30) && VoiceRecorder.opusForSdk(35), "29 and later are Opus");
        check(VoiceRecorder.mimeForSdk(28).equals("audio/mp4"), "API 28 mime is AAC in MP4, got " + VoiceRecorder.mimeForSdk(28));
        check(VoiceRecorder.mimeForSdk(29).equals("audio/ogg; codecs=opus"), "API 29 mime is Opus in OGG, got " + VoiceRecorder.mimeForSdk(29));
        check(VoiceRecorder.mimeForSdk(35).equals("audio/ogg; codecs=opus"), "a newer API keeps Opus in OGG");

        // The cache file name follows the format, so a stale file of the other format is never reused.
        check(VoiceRecorder.recordingName(true).equals("voice-note.ogg"), "Opus name is voice-note.ogg");
        check(VoiceRecorder.recordingName(false).equals("voice-note.m4a"), "AAC name is voice-note.m4a");

        // The state machine: one recording at a time, elapsed from the start, stop ends it, restart works.
        VoiceRecorder.Machine machine = new VoiceRecorder.Machine();
        check(machine.phase() == VoiceRecorder.Phase.IDLE, "starts idle");
        check(machine.elapsed(5_000) == 0, "elapsed is zero while idle");
        check(!machine.stop(), "stopping when idle is refused");
        check(machine.start(1_000), "the first start succeeds");
        check(machine.phase() == VoiceRecorder.Phase.RECORDING, "now recording");
        check(!machine.start(2_000), "a second start is refused");
        check(machine.elapsed(1_000) == 0, "elapsed at the start is zero");
        check(machine.elapsed(4_250) == 3_250, "elapsed counts from the start");
        check(machine.elapsed(1_000 + VoiceRecorder.MAX_MILLIS + 5_000) == VoiceRecorder.MAX_MILLIS, "elapsed clamps at the cap");
        check(machine.stop(), "stop ends the recording");
        check(machine.phase() == VoiceRecorder.Phase.IDLE, "idle again after stop");
        check(!machine.stop(), "stopping twice is refused");
        check(machine.elapsed(99_000) == 0, "elapsed is zero once idle");
        check(machine.start(50_000), "a new recording can start after the first ended");
        check(machine.elapsed(53_000) == 3_000, "the new recording counts from its own start");

        // How tall a sound is drawn as it comes.
        check(VoiceRecorder.level(0) == 0 && VoiceRecorder.level(-5) == 0 && VoiceRecorder.level(32_767) == 1, "silence and the loudest");
        check(VoiceRecorder.level(100) < .1f && VoiceRecorder.level(1_500) > .4f && VoiceRecorder.level(1_500) < VoiceRecorder.level(8_000),
                "quiet speech shows, and louder is taller");

        // What a sent note states: whole seconds, rounded up, and its loudness as bars.
        byte[] shape = VoiceRecorder.shape(259_100, new int[] { 0, 8_000, 16_000, 4_000 }, 4);
        check(shape.length == 4 + VoiceRecorder.BARS && shape[2] == 1 && shape[3] == 4, "260 seconds, high byte first");
        check(shape[4] == 0 && shape[4 + 16] == 50 && shape[4 + 32] == 100 && shape[4 + 63] == 25, "bars against the loudest");
        int[] many = new int[3_001];
        many[3_000] = 32_767;
        check(VoiceRecorder.shape(300_000, many, 3_001)[4 + 63] == 100, "the last sound is in the last bar");
        check(VoiceRecorder.shape(1_000, new int[] { 10 }, 1)[4] == 1, "near silence stays low");
        check(VoiceRecorder.shape(1_000, many, 0).length == 4, "nothing measured, only a length");
        check(VoicePlayer.Shape.of(shape).millis == 260_000 && VoicePlayer.Shape.of(shape).bars != null, "read back as sent");

        byte[] same = VoiceRecorder.shapeOf(shape, () -> { throw new AssertionError("not needed"); });
        check(same != shape && java.util.Arrays.equals(same, shape), "sent on with what it stated, in a copy");
        check(java.util.Arrays.equals(VoiceRecorder.shapeOf(null, () -> 400_500), new byte[] {0, 0, 1, (byte) 145}),
                "else its length, past our own limit too");
        check(VoiceRecorder.shapeOf(new byte[4], () -> 0).length == 0, "nothing known, nothing stated");

        System.out.println("VoiceRecorderTest passed");
    }
}