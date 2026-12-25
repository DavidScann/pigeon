package org.messengpui.nativeapp;

public final class NativeAuthLayoutPolicyTest {
    private static void equal(int expected, int actual) {
        if (expected != actual) throw new AssertionError(expected + " != " + actual);
    }
    private static void close(float expected, float actual) {
        if (Math.abs(expected - actual) > .01f) throw new AssertionError(expected + " != " + actual);
    }
    public static void main(String[] args) {
        // Preserve the reference portrait canvas and its existing footer coordinates.
        equal(1080, NativeAuthLayoutPolicy.contentWidth(1080, 0, 0, 3));
        close(2400, NativeAuthLayoutPolicy.loginCanvasHeight(2400, 1080));
        float safeCanvas = NativeAuthLayoutPolicy.loginCanvasHeight(2400 - 63, 1080);
        close(safeCanvas, NativeAuthLayoutPolicy.loginCanvasHeight(1558, 720));
        // Split-screen and landscape use the actual safe content width.
        equal(672, NativeAuthLayoutPolicy.contentWidth(720, 24, 24, 2));
        equal(960, NativeAuthLayoutPolicy.contentWidth(2560, 72, 72, 2));
        // Short/IME-reduced screens scroll instead of lifting the footer into the form.
        float shortCanvas = NativeAuthLayoutPolicy.loginCanvasHeight(360, 1080);
        close(2000, shortCanvas);
        close(3000, NativeAuthLayoutPolicy.loginCanvasHeight(3000, 1080));
        // Defensive measurement: malformed/oversized inset data cannot create zero width.
        equal(1, NativeAuthLayoutPolicy.contentWidth(320, Integer.MAX_VALUE, Integer.MAX_VALUE, 1));
        equal(320, NativeAuthLayoutPolicy.contentWidth(320, -10, -10, Float.NaN));
        close(2000, NativeAuthLayoutPolicy.loginCanvasHeight(-1, 0));
        if (NativeAuthLayoutPolicy.requiresTextReflow(1f)
                || NativeAuthLayoutPolicy.requiresTextReflow(.85f)
                || NativeAuthLayoutPolicy.requiresTextReflow(Float.NaN)
                || !NativeAuthLayoutPolicy.requiresTextReflow(1.3f)
                || !NativeAuthLayoutPolicy.requiresTextReflow(2f)) {
            throw new AssertionError("text reflow must be opt-in for enlarged system text");
        }
        // Literal measured heights: the next recovery row must clear enlarged wrapped text.
        int[] recovery = NativeAuthLayoutPolicy.flowTops(
            new int[]{265, 350, 474, 684, 831}, new int[]{180, 150, 240, 160, 180},
            new int[]{0, 0, 27, 53, 31}, new boolean[]{true, true, true, true, true});
        int[] recoveryExpected = {265, 445, 622, 915, 1106};
        for (int i = 0; i < recovery.length; i++) equal(recoveryExpected[i], recovery[i]);
        // Stacked name fields keep one stable order; a hidden error reserves no space.
        int[] nameTops = {265, 356, 474, 474, 644, 684, 2158};
        int[] nameHeights = {130, 120, 230, 230, 120, 160, 140};
        int[] nameGaps = {0, 0, 21, 31, 13, 53, 68};
        boolean[] nameVisible = {true, true, true, true, false, true, true};
        int[] noError = NativeAuthLayoutPolicy.flowTops(nameTops, nameHeights, nameGaps, nameVisible);
        equal(536, noError[2]); equal(797, noError[3]); equal(-1, noError[4]); equal(1080, noError[5]);
        nameVisible[4] = true;
        nameTops[5] = 754;
        int[] withError = NativeAuthLayoutPolicy.flowTops(nameTops, nameHeights, nameGaps, nameVisible);
        equal(1040, withError[4]); equal(1213, withError[5]); equal(2158, withError[6]);
        // A taller last field or error continues moving the action rather than overlapping it.
        nameHeights[3] = 400;
        nameHeights[4] = 190;
        int[] largerError = NativeAuthLayoutPolicy.flowTops(nameTops, nameHeights, nameGaps, nameVisible);
        equal(1210, largerError[4]); equal(1453, largerError[5]);
        // Preserve intended large whitespace when it still fits; grow when text needs it.
        int[] registration = NativeAuthLayoutPolicy.flowTops(
            new int[]{1095, 1336, 1537, 2031, 2179}, new int[]{450, 370, 270, 190, 190},
            new int[]{0, 10, 14, 68, 32}, new boolean[]{true, true, true, true, true});
        int[] registrationExpected = {1095, 1555, 1939, 2277, 2499};
        for (int i = 0; i < registration.length; i++) equal(registrationExpected[i], registration[i]);
        int[] bounded = NativeAuthLayoutPolicy.flowTops(new int[]{Integer.MAX_VALUE, 1},
            new int[]{Integer.MAX_VALUE, 10}, new int[]{0, Integer.MAX_VALUE}, new boolean[]{true, true});
        equal(Integer.MAX_VALUE, bounded[1]);
        try {
            NativeAuthLayoutPolicy.flowTops(new int[]{1}, new int[0], new int[]{0}, new boolean[]{true});
            throw new AssertionError("mismatched rows accepted");
        } catch (IllegalArgumentException expected) { }
        System.out.println("PASS auth safe-width/reference/short-viewport and measured large-text flow policy");
    }
}
