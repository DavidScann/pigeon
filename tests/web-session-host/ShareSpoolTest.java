package org.messengpui.nativeapp;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Arrays;

public final class ShareSpoolTest {
    private static int assertions;

    private static void check(boolean value, String what) {
        assertions++;
        if (!value) throw new AssertionError(what);
    }

    private static boolean fails(ShareSpool spool, int index) {
        try { spool.read(index); return false; } catch (IOException expected) { return true; }
    }

    public static void main(String[] args) throws Exception {
        File root = new File(Files.createTempDirectory("spool").toFile(), "shared");
        byte[] one = "a shared picture".getBytes(StandardCharsets.UTF_8), two = new byte[AttachmentInput.LIMIT];
        Arrays.fill(two, (byte) 7);
        ShareSpool spool = new ShareSpool(root);
        spool.add(one);
        spool.add(two);
        check(spool.count() == 2 && Arrays.equals(spool.read(1), two) && Arrays.equals(spool.read(0), one)
                && Arrays.equals(spool.read(0), one), "any order, any number of times");
        check(fails(spool, 2) && fails(spool, -1), "nothing else");
        File directory = root.listFiles()[0];
        byte[] saved = Files.readAllBytes(new File(directory, "0").toPath());
        check(!new String(saved, StandardCharsets.ISO_8859_1).contains("shared"), "not readable on disk");
        File left = new File(root, "left");
        check(left.mkdir() && new File(left, "0").createNewFile(), "from a killed process");
        ShareSpool other = new ShareSpool(root);
        check(!left.exists() && Arrays.equals(spool.read(0), one), "removes what was left, not what is in use");
        other.close();
        Files.write(new File(directory, "1").toPath(), saved);
        check(fails(spool, 1) && !fails(spool, 0), "file order is authenticated");
        saved[0] ^= 1;
        Files.write(new File(directory, "0").toPath(), saved);
        check(fails(spool, 0), "a changed file is refused");
        Files.write(new File(directory, "0").toPath(), new byte[4]);
        check(fails(spool, 0), "a short read is refused");
        boolean refused = false;
        try { spool.add(new byte[0]); } catch (IOException expected) { refused = true; }
        check(refused && spool.count() == 2, "invalid data did not displace the next file");
        for (int i = 2; i < ShareInput.MAX_FILES; i++) spool.add(one);
        refused = false;
        try { spool.add(one); } catch (IOException expected) { refused = true; }
        check(refused && spool.count() == ShareInput.MAX_FILES, "bounded count");
        spool.close();
        spool.close();
        check(fails(spool, 1) && root.listFiles().length == 0, "nothing stays");
        check(ShareInput.label(3, 3, 0).equals("3 files") && ShareInput.label(1, 2, 0).startsWith("1 file selected. Skipped 1")
                && ShareInput.label(4, 6, 0).contains("Skipped 2"), "says what is left out");
        Files.delete(root.toPath());
        Files.delete(root.getParentFile().toPath());
        System.out.println("ShareSpoolTest: " + assertions + " assertions passed");
    }
}
