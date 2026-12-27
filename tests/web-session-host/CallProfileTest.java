package org.messengpui.nativeapp;

import java.io.File;
import java.nio.file.Files;

/** What the call page keeps: the same account's stays, anyone else's is erased. */
public final class CallProfileTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    public static void main(String[] args) throws Exception {
        File root = Files.createTempDirectory("call-profile").toFile();
        File data = new File(root, "data"), cache = new File(root, "cache"), safe = new File(root, "no_backup");
        check(data.mkdir() && cache.mkdir() && safe.mkdir(), "folders");
        File keys = new File(data, "app_webview_call/Default/IndexedDB/keys"), page = new File(cache, "webview_call/page");
        File other = new File(data, "app_webview/Default/Cookies");
        CallProfile profile = new CallProfile(data, cache, safe);
        for (File each : new File[]{keys, page, other}) { check(each.getParentFile().mkdirs(), "folder"); Files.write(each.toPath(), new byte[]{1}); }
        check(profile.open("1") && !keys.exists() && !page.exists(), "data of an unknown owner is erased");
        check(keys.getParentFile().mkdirs(), "folder");
        Files.write(keys.toPath(), new byte[]{1});
        check(profile.open("1") && keys.exists(), "the same account's stays");
        check(profile.open("2") && !keys.exists(), "another account's is erased");
        check(keys.getParentFile().mkdirs(), "folder");
        Files.write(keys.toPath(), new byte[]{1});
        check(profile.forget() && !keys.exists() && safe.list().length == 0, "signing out erases it");
        check(profile.forget(), "nothing left to erase");
        check(other.exists(), "other browser data is left alone");
        System.out.println("CallProfileTest: " + checks + " checks");
    }
}
