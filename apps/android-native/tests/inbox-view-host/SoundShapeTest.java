package org.messengpui.nativeapp;

/** What a voice message made of a song states of its sound. */
public final class SoundShapeTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static byte[] shape(int rate, int... tenths) {
        SoundShape shape = new SoundShape(rate);
        for (int loud : tenths) for (int i = 0; i < rate / 10; i++) shape.add(i % 2 == 0 ? loud : -loud);
        return shape.stated(rate);
    }

    private static int seconds(byte[] shape) { return (shape[0] & 255) << 24 | (shape[1] & 255) << 16 | (shape[2] & 255) << 8 | shape[3] & 255; }

    public static void main(String[] args) {
        check(new SoundShape(48_000).stated(48_000).length == 0, "no sound states nothing");
        byte[] three = shape(48_000, 5_000, 10_000, 2_500);
        check(three.length == 7 && seconds(three) == 1, "a part of a second counts as one");
        check(three[4] == 50 && three[5] == 100 && three[6] == 25, "heights stand against the loudest");
        int[] silence = new int[30];
        byte[] quiet = shape(8_000, silence);
        check(seconds(quiet) == 3 && quiet.length == 34 && quiet[4] == 0, "silence is flat");
        int[] song = new int[6_010];
        for (int i = 0; i < song.length; i++) song[i] = i * 5;
        byte[] rising = shape(8_000, song);
        check(seconds(rising) == 601 && rising.length == 4 + SoundShape.BARS && rising[4 + SoundShape.BARS - 1] == 100, "ten minutes are not cut");
        for (int i = 5; i < rising.length; i++) check(rising[i] >= rising[i - 1], "bar " + i);
        SoundShape part = new SoundShape(48_000);
        part.add(9_000);
        check(part.stated(48_000).length == 5, "one frame is a bar");
        System.out.println("SoundShapeTest passed (" + checks + " checks)");
    }
}
