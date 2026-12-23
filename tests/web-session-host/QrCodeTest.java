package org.messengpui.nativeapp;

import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;

/**
 * The QR code of an invite link. Each pinned symbol was drawn to an image and read back to its text
 * with an independent reader (zbarimg) before its digest was written here.
 */
public final class QrCodeTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        checks++;
        if (!condition) throw new AssertionError(label);
    }

    private static byte[] text(int length) {
        StringBuilder s = new StringBuilder("https://example.org/j/");
        while (s.length() < length) s.append("abcdefghij0123456789".charAt((s.length() * 7) % 20));
        return s.substring(0, length).getBytes(StandardCharsets.UTF_8);
    }

    private static String digest(boolean[][] modules) throws Exception {
        MessageDigest sha = MessageDigest.getInstance("SHA-256");
        for (boolean[] row : modules) for (boolean dark : row) sha.update((byte) (dark ? 1 : 0));
        byte[] out = sha.digest();
        StringBuilder hex = new StringBuilder();
        for (int i = 0; i < 8; i++) hex.append(String.format("%02x", out[i] & 255));
        return hex.toString();
    }

    public static void main(String[] args) throws Exception {
        // Length of the text, modules on a side, digest of the modules row by row.
        String[][] read = {
                {"1", "21", "6e79d4b345172410"},
                {"14", "21", "9bb4c4217adf7817"},
                {"15", "25", "9e98144099ffa876"},
                {"60", "33", "85d71dfd00e58317"},
                {"150", "49", "032f8819e8383a4f"},
                {"400", "77", "d991f3d74aab9da4"},
                {"1024", "121", "7d25ba94b170c7ca"},
                {"2331", "177", "4f90f09d1bcd3eaa"},
        };
        for (String[] symbol : read) {
            boolean[][] modules = QrCode.encode(text(Integer.parseInt(symbol[0])));
            int side = Integer.parseInt(symbol[1]);
            check(modules.length == side && modules[0].length == side, "size for " + symbol[0]);
            check(symbol[2].equals(digest(modules)), "modules for " + symbol[0]);
        }
        check(QrCode.encode(new byte[2332]) == null && QrCode.encode(null) == null, "what does not fit");
        System.out.println("QrCodeTest ok (" + checks + " checks)");
    }
}
