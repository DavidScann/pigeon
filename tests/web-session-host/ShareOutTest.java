package org.messengpui.nativeapp;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;

/** The shared-file provider answers only its one live address, and leaves no file behind. */
public final class ShareOutTest {
    private static final String AUTHORITY = SharedFileProvider.authority("org.messengpui.nativeapp");
    private static int checks;
    private static void check(boolean value) {
        if (!value) throw new AssertionError("share out check " + (checks + 1));
        ++checks;
    }

    private static ShareOut.Live at(ShareOut store, String path, long now) {
        return store.resolve(AUTHORITY, AUTHORITY, "content", path, null, null, now);
    }

    public static void main(String[] args) throws IOException {
        File root = Files.createTempDirectory("share-out-test").toFile();
        File directory = new File(root, ShareOut.DIRECTORY);
        ShareOut store = new ShareOut();
        check(at(store, "/anything", 0) == null);
        // A file left by a killed process goes at the next start or share.
        check(directory.mkdirs());
        File leftover = new File(directory, "old");
        Files.write(leftover.toPath(), new byte[] {1});

        ShareOut.Live first = store.publish(directory, new byte[] {1, 2, 3}, "../Photo.jpg", "image/jpeg", 1_000);
        check(!leftover.exists() && first.file.length() == 3 && first.name.equals("Photo.jpg"));
        check(first.token.matches("[0-9a-f]{32}") && first.file.getName().equals(first.token));
        String path = "/" + first.token;
        check(at(store, path, 1_001) == first && store.holds(first.token));
        for (String refused : new String[] {null, "", "/", first.token, path + "/", "/" + path, path + "/x",
                "/x/.." + path, "/%2E%2E/" + first.token, path + "%00", path.toUpperCase(java.util.Locale.ROOT),
                "/old", "/../secret", path.substring(0, path.length() - 1)}) {
            check(at(store, refused, 1_001) == null);
        }
        check(store.resolve("other", AUTHORITY, "content", path, null, null, 1_001) == null);
        check(store.resolve(null, AUTHORITY, "content", path, null, null, 1_001) == null);
        check(store.resolve(AUTHORITY, AUTHORITY, "file", path, null, null, 1_001) == null);
        check(store.resolve(AUTHORITY, AUTHORITY, "content", path, "q=1", null, 1_001) == null);
        check(store.resolve(AUTHORITY, AUTHORITY, "content", path, null, "f", 1_001) == null);
        check(at(store, path, 1_000 + ShareOut.LIFETIME_MS) == null);

        ShareOut.Live second = store.publish(directory, new byte[] {4}, "a", "text/plain", 2_000);
        check(!first.file.exists() && at(store, path, 2_001) == null && !store.holds(first.token));
        check(at(store, "/" + second.token, 2_001) == second);
        store.erase(directory);
        check(!second.file.exists() && !directory.exists() && at(store, "/" + second.token, 2_001) == null);

        for (byte[] bad : new byte[][] {null, new byte[0], new byte[AttachmentInput.LIMIT + 1]}) {
            boolean refused = false;
            try { store.publish(directory, bad, "a", "text/plain", 1); }
            catch (IOException expected) { refused = true; }
            check(refused);
        }
        store.erase(directory);
        check(root.delete());
        System.out.println("PASS share out (" + checks + " checks)");
    }
}
