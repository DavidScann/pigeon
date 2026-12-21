package org.messengpui.nativeapp;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.nio.channels.FileChannel;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;

/** The end-to-end data key has its own Keystore namespace, directory and AAD domain. Synthetic only. */
public final class E2eeKeyNamespaceTest {
    private static int checks;
    private static final String ACCOUNT = "100000000000001";

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    /** One shared Keystore, as on the device: every namespace lives in the same provider. */
    private static final class Keys implements NativeSessionStore.Keys {
        final Map<String, SecretKey> values = new HashMap<>();
        public SecretKey create(String alias) throws Exception {
            KeyGenerator generator = KeyGenerator.getInstance("AES"); generator.init(256);
            SecretKey key = generator.generateKey();
            if (values.putIfAbsent(alias, key) != null) throw new IOException("collision");
            return key;
        }
        public SecretKey get(String alias) { return values.get(alias); }
        public List<String> aliases() { return new ArrayList<>(values.keySet()); }
        public void delete(String alias) { values.remove(alias); }
    }

    private static final class Publication implements NativeSessionStore.Publication {
        public void replace(Path temporary, Path target) throws Exception {
            Files.move(temporary, target, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
        }
        public void syncDirectory(Path directory) throws Exception {
            try (FileChannel channel = FileChannel.open(directory, StandardOpenOption.READ)) { channel.force(true); }
        }
    }

    private static long count(Keys keys, String prefix) {
        return keys.aliases().stream().filter(alias -> alias.startsWith(prefix)).count();
    }

    public static void main(String[] args) throws Exception {
        String native_ = "messengpui.native.session.v1.";
        // No namespace is a prefix of another, so alias filtering can never cross over.
        String[] prefixes = { native_, NativeSessionStore.WEB_KEY_PREFIX, NativeSessionStore.E2EE_KEY_PREFIX };
        for (int i = 0; i < prefixes.length; i++)
            for (int j = 0; j < prefixes.length; j++)
                if (i != j) check(!prefixes[i].startsWith(prefixes[j]), "prefix " + i + "/" + j);

        Path root = Files.createTempDirectory("e2ee-key-namespace-");
        try {
            Keys keys = new Keys(); Publication publication = new Publication();
            NativeSessionStore web = new NativeSessionStore(root.resolve("web-session-v1"),
                    "app/web-session", NativeSessionStore.WEB_KEY_PREFIX, keys, publication);
            NativeSessionStore e2ee = new NativeSessionStore(root.resolve("e2ee-key-v1"),
                    "app/e2ee-device-key", NativeSessionStore.E2EE_KEY_PREFIX, keys, publication);

            web.saveCandidate(ACCOUNT, "synthetic-cookie-record".getBytes());
            byte[] key = NativeE2eeKey.loadOrCreate(e2ee, ACCOUNT);
            check(key.length == NativeE2eeKey.KEY_BYTES, "key size");
            check(count(keys, NativeSessionStore.WEB_KEY_PREFIX) == 1 && count(keys, NativeSessionStore.E2EE_KEY_PREFIX) == 1,
                    "one alias per namespace");

            // The same key comes back, and it is not all zero.
            byte[] again = NativeE2eeKey.loadOrCreate(e2ee, ACCOUNT);
            check(Arrays.equals(key, again), "stable key");
            boolean nonzero = false; for (byte b : key) nonzero |= b != 0;
            check(nonzero, "random key");

            // Clearing the web session leaves the data key alone, and clearing the key leaves the cookies alone.
            web.clear(ACCOUNT);
            check(Arrays.equals(key, NativeE2eeKey.loadOrCreate(e2ee, ACCOUNT)), "web clear keeps data key");
            web.saveCandidate(ACCOUNT, "synthetic-cookie-record".getBytes());
            NativeE2eeKey.discard(e2ee, ACCOUNT);
            try (NativeSessionStore.Candidate cookies = web.readCandidate(ACCOUNT)) { check(cookies != null, "cookies survive key discard"); }
            check(count(keys, NativeSessionStore.WEB_KEY_PREFIX) == 1, "web alias intact");
            byte[] fresh = NativeE2eeKey.loadOrCreate(e2ee, ACCOUNT);
            check(!Arrays.equals(key, fresh), "a discarded key is never reused");

            // The wrong domain cannot read the data key's file: separate stores are not interchangeable.
            NativeSessionStore wrongDomain = new NativeSessionStore(root.resolve("e2ee-key-v1"),
                    "app/web-session", NativeSessionStore.E2EE_KEY_PREFIX, keys, publication);
            boolean rejected = false;
            try { wrongDomain.readCandidate(ACCOUNT); } catch (NativeSessionStore.StoreException e) { rejected = true; }
            check(rejected, "domain separation");

            // A stored record of the wrong size is reported, never replaced.
            NativeSessionStore odd = new NativeSessionStore(root.resolve("odd-v1"), "app/odd",
                    NativeSessionStore.E2EE_KEY_PREFIX + "odd.", keys, publication);
            odd.saveCandidate(ACCOUNT, new byte[7]);
            rejected = false;
            try { NativeE2eeKey.loadOrCreate(odd, ACCOUNT); }
            catch (NativeSessionStore.StoreException e) { rejected = e.failure == NativeSessionStore.Failure.CORRUPT; }
            check(rejected, "wrong-size key");

            // The state file name matches the Rust store, and erasing it also removes a half-written temporary.
            check(NativeE2eeKey.stateFileName(ACCOUNT).equals("e2ee-device-100000000000001.bin"), "file name");
            java.io.File folder = root.toFile();
            Files.write(root.resolve("e2ee-device-" + ACCOUNT + ".bin"), new byte[] { 1 });
            Files.write(root.resolve("e2ee-device-" + ACCOUNT + ".bin.tmp"), new byte[] { 2 });
            Files.write(root.resolve("e2ee-device-100000000000002.bin"), new byte[] { 3 });
            Files.write(root.resolve("draft-" + ACCOUNT + "-v1-xyz"), new byte[] {4});
            Files.write(root.resolve("draft-" + ACCOUNT + "-v1-xyz.tmp"), new byte[] {5});
            Files.write(root.resolve("draft-" + ACCOUNT + "2-v1-xyz"), new byte[] {6});
            check(NativeE2eeKey.eraseStateFiles(folder, ACCOUNT), "erase");
            check(!Files.exists(root.resolve("e2ee-device-" + ACCOUNT + ".bin"))
                    && !Files.exists(root.resolve("e2ee-device-" + ACCOUNT + ".bin.tmp")), "both gone");
            check(Files.exists(root.resolve("e2ee-device-100000000000002.bin")), "another account's file stays");
            check(!Files.exists(root.resolve("draft-" + ACCOUNT + "-v1-xyz"))
                    && !Files.exists(root.resolve("draft-" + ACCOUNT + "-v1-xyz.tmp")), "draft and temporary removed");
            check(Files.exists(root.resolve("draft-" + ACCOUNT + "2-v1-xyz")), "only exact account drafts");
            check(NativeE2eeKey.eraseStateFiles(folder, ACCOUNT), "erase twice");
            check(!NativeE2eeKey.eraseStateFiles(folder, "../x") && !NativeE2eeKey.eraseStateFiles(folder, null), "bad account");
        } finally {
            try (java.util.stream.Stream<Path> entries = Files.walk(root)) {
                for (Path entry : (Iterable<Path>) entries.sorted(java.util.Comparator.reverseOrder())::iterator) Files.deleteIfExists(entry);
            }
        }
        System.out.println("E2eeKeyNamespaceTest ok (" + checks + " checks)");
    }
}
