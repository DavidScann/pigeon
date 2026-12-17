package org.messengpui.nativeapp;

import java.io.IOException;
import java.nio.channels.FileChannel;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.nio.file.attribute.PosixFilePermissions;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Callable;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;

/** Real JDK AES/GCM and real private/atomic filesystem operations; no Android provider claim. */
public final class NativeSessionStoreTest {
    private static int checks;
    private static final String ACCOUNT = "99001122334455667788990011223344";
    private static final byte[] FIRST = "host-fixture-candidate-secret-first-0123456789".getBytes(StandardCharsets.UTF_8);
    private static final byte[] SECOND = "host-fixture-candidate-secret-second-9876543210".getBytes(StandardCharsets.UTF_8);
    private static final class Keys implements NativeSessionStore.Keys {
        final Map<String, SecretKey> values = new HashMap<>();
        boolean failCreate, failDelete, ignoreDelete;
        public SecretKey create(String alias) throws Exception {
            if (failCreate) throw new IOException("fixture failure");
            KeyGenerator generator = KeyGenerator.getInstance("AES"); generator.init(256);
            SecretKey key = generator.generateKey();
            check(values.putIfAbsent(alias, key) == null, "unique generation"); return key;
        }
        public SecretKey get(String alias) { return values.get(alias); }
        public List<String> aliases() { return new ArrayList<>(values.keySet()); }
        public void delete(String alias) throws Exception {
            if (failDelete) throw new IOException("fixture failure");
            if (!ignoreDelete) values.remove(alias);
        }
    }
    private static final class Publication implements NativeSessionStore.Publication {
        boolean failBefore, failAfter, failSync, failParentOnce;
        final List<Path> synced = new ArrayList<>();
        public void replace(Path temporary, Path target) throws Exception {
            if (failBefore) throw new IOException("fixture failure");
            Files.move(temporary, target, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
            if (failAfter) throw new IOException("fixture failure");
        }
        public void syncDirectory(Path directory) throws Exception {
            synced.add(directory);
            if (failParentOnce && !directory.getFileName().toString().equals("no-backup-session")) {
                failParentOnce = false; throw new IOException("fixture parent sync failure");
            }
            if (failSync && directory.getFileName().toString().equals("no-backup-session")) throw new IOException("fixture failure");
            try (FileChannel channel = FileChannel.open(directory, StandardOpenOption.READ)) { channel.force(true); }
        }
    }
    static final class Fixture implements AutoCloseable {
        final Path root, directory, file;
        final Keys keys = new Keys(); final Publication publication = new Publication();
        final NativeSessionStore store;
        Fixture() throws Exception {
            root = Files.createTempDirectory("protected-session-host-");
            directory = root.resolve("no-backup-session"); file = directory.resolve("candidate.bin");
            store = reopen("org.messengpui.nativeapp");
        }
        NativeSessionStore reopen(String domain) { return new NativeSessionStore(directory, domain, keys, publication); }
        public void close() throws IOException {
            try (java.util.stream.Stream<Path> entries = Files.walk(root)) {
                for (Path entry : (Iterable<Path>) entries.sorted(java.util.Comparator.reverseOrder())::iterator) Files.deleteIfExists(entry);
            }
        }
    }
    private interface Operation { void run() throws Exception; }
    private static synchronized void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message); checks++;
    }
    private static void failure(NativeSessionStore.Failure expected, Operation operation) throws Exception {
        failure(expected, null, operation);
    }
    private static void failure(NativeSessionStore.Failure expected, NativeSessionStore.Outcome outcome, Operation operation) throws Exception {
        try { operation.run(); throw new AssertionError("expected " + expected); }
        catch (NativeSessionStore.StoreException e) {
            check(e.failure == expected, "failure category " + expected);
            if (outcome != null) check(e.outcome == outcome, "explicit persistence outcome");
            check(!e.toString().contains(ACCOUNT) && !e.toString().contains("host-fixture"), "redacted failure");
        }
    }
    private static byte[] read(NativeSessionStore store) throws Exception {
        try (NativeSessionStore.Candidate candidate = store.readCandidate(ACCOUNT)) { return candidate.takeBytes(); }
    }
    private static void roundTripAndPrivacy() throws Exception {
        try (Fixture f = new Fixture()) {
            check(f.store.readCandidate() == null, "empty restore");
            check(f.publication.synced.contains(f.root), "created directory parent synced");
            check(f.store.readCandidate(ACCOUNT) == null, "empty expected restore");
            byte[] input = FIRST.clone(); f.store.saveCandidate(ACCOUNT, input); Arrays.fill(input, (byte) 0);
            try (NativeSessionStore.Candidate candidate = f.reopen("org.messengpui.nativeapp").readCandidate()) {
                check(ACCOUNT.equals(candidate.accountId()), "encrypted account restores without hint");
                check(!candidate.toString().contains(ACCOUNT), "redacted candidate");
                check(Arrays.equals(FIRST, candidate.takeBytes()), "snapshot input ownership");
                try { candidate.takeBytes(); throw new AssertionError("one transfer only"); }
                catch (IllegalStateException expected) { checks++; }
            }
            check(Files.getPosixFilePermissions(f.directory).equals(PosixFilePermissions.fromString("rwx------")), "private directory");
            try (java.util.stream.Stream<Path> files = Files.list(f.directory)) {
                for (Path path : (Iterable<Path>) files::iterator) {
                    check(!path.toString().endsWith(".pending"), "no leftover temporary");
                    check(Files.getPosixFilePermissions(path).equals(PosixFilePermissions.fromString("rw-------")), "private file");
                    String bytes = new String(Files.readAllBytes(path), StandardCharsets.ISO_8859_1);
                    check(!bytes.contains(ACCOUNT) && !bytes.contains(new String(FIRST, StandardCharsets.UTF_8)), "no account/candidate plaintext on disk");
                }
            }
            byte[] owned = FIRST.clone(); NativeSessionStore.Candidate candidate = new NativeSessionStore.Candidate(ACCOUNT, owned);
            candidate.close(); check(Arrays.equals(owned, new byte[owned.length]), "close clears owned buffer");
        }
    }
    private static void accountBindingAndLimits() throws Exception {
        try (Fixture f = new Fixture()) {
            failure(NativeSessionStore.Failure.INVALID_INPUT, () -> f.store.saveCandidate("", FIRST));
            failure(NativeSessionStore.Failure.INVALID_INPUT, () -> f.store.saveCandidate("has space", FIRST));
            failure(NativeSessionStore.Failure.INVALID_INPUT, () -> f.store.saveCandidate("\u00e9", FIRST));
            failure(NativeSessionStore.Failure.INVALID_INPUT, () -> f.store.saveCandidate(ACCOUNT, new byte[0]));
            failure(NativeSessionStore.Failure.INVALID_INPUT, () -> f.store.saveCandidate(ACCOUNT, new byte[NativeSessionStore.MAX_CANDIDATE_BYTES + 1]));
            failure(NativeSessionStore.Failure.INVALID_INPUT, () -> f.store.readCandidate(null));
            f.store.saveCandidate(ACCOUNT, FIRST); byte[] original = Files.readAllBytes(f.file);
            failure(NativeSessionStore.Failure.ACCOUNT_MISMATCH, () -> f.store.readCandidate("another-account"));
            failure(NativeSessionStore.Failure.ACCOUNT_MISMATCH, () -> f.store.saveCandidate("another-account", SECOND));
            failure(NativeSessionStore.Failure.ACCOUNT_MISMATCH, () -> f.store.clear("another-account"));
            check(Arrays.equals(original, Files.readAllBytes(f.file)), "mismatch never replaces state");
            f.store.clear(ACCOUNT); check(f.keys.values.size() == 1 && f.store.readCandidate() == null, "clear leaves only encrypted empty tombstone");
            failure(NativeSessionStore.Failure.ACCOUNT_MISMATCH, () -> f.store.clear("another-account"));
            byte[] tombstone = Files.readAllBytes(f.file);
            Files.write(f.file, original);
            failure(NativeSessionStore.Failure.INCONSISTENT, () -> f.store.readCandidate());
            Files.write(f.file, tombstone);

            String maxAccount = new String(new char[NativeSessionStore.MAX_ACCOUNT_BYTES]).replace('\0', 'A');
            byte[] maximum = new byte[NativeSessionStore.MAX_CANDIDATE_BYTES]; maximum[maximum.length - 1] = 87;
            f.store.saveCandidate(maxAccount, maximum);
            try (NativeSessionStore.Candidate max = f.store.readCandidate(maxAccount)) { check(Arrays.equals(maximum, max.takeBytes()), "exact size boundaries"); }
            failure(NativeSessionStore.Failure.INVALID_INPUT, () -> f.store.saveCandidate(maxAccount + "A", FIRST));
        }
    }
    private static void corruptionAndReplacement() throws Exception {
        try (Fixture f = new Fixture()) {
            f.store.saveCandidate(ACCOUNT, FIRST); byte[] original = Files.readAllBytes(f.file);
            byte[] mutation = original.clone(); mutation[7] ^= 1; Files.write(f.file, mutation);
            failure(NativeSessionStore.Failure.CORRUPT, () -> f.store.readCandidate());
            mutation = original.clone(); mutation[mutation.length - 1] ^= 1; Files.write(f.file, mutation);
            failure(NativeSessionStore.Failure.CORRUPT, () -> f.store.readCandidate());
            Files.write(f.file, Arrays.copyOf(original, 12));
            failure(NativeSessionStore.Failure.CORRUPT, () -> f.store.readCandidate());
            Files.write(f.file, new byte[NativeSessionStore.MAX_CANDIDATE_BYTES + 1024]);
            failure(NativeSessionStore.Failure.CORRUPT, () -> f.store.readCandidate());
            Files.write(f.file, original);
            failure(NativeSessionStore.Failure.CORRUPT, () -> f.reopen("another.package").readCandidate());
            f.store.saveCandidate(ACCOUNT, SECOND); byte[] latest = Files.readAllBytes(f.file);
            check(!Arrays.equals(original, latest) && f.keys.values.size() == 1, "generation rotation");
            Files.write(f.file, original);
            failure(NativeSessionStore.Failure.INCONSISTENT, () -> f.store.readCandidate());
            Files.write(f.file, latest); check(Arrays.equals(SECOND, read(f.store)), "latest still restores");
            Path external = f.root.resolve("external"); Files.write(external, latest); Files.delete(f.file); Files.createSymbolicLink(f.file, external);
            failure(NativeSessionStore.Failure.STORAGE, () -> f.store.readCandidate());
            Files.delete(f.file); Files.write(f.file, latest); f.keys.values.clear();
            failure(NativeSessionStore.Failure.INCONSISTENT, () -> f.store.readCandidate());
        }
        try (Fixture f = new Fixture()) {
            Files.createSymbolicLink(f.directory, f.root);
            failure(NativeSessionStore.Failure.STORAGE, () -> f.store.readCandidate());
        }
    }
    private static void failedPublication() throws Exception {
        try (Fixture f = new Fixture()) {
            f.publication.failParentOnce = true;
            failure(NativeSessionStore.Failure.STORAGE, NativeSessionStore.Outcome.UNCHANGED, () -> f.store.saveCandidate(ACCOUNT, FIRST));
            check(f.keys.values.isEmpty(), "parent failure occurs before any key creation");
            f.store.saveCandidate(ACCOUNT, FIRST);
            check(java.util.Collections.frequency(f.publication.synced, f.root) == 2, "retry syncs already-created directory parent");
            check(Arrays.equals(FIRST, read(f.store)), "retry after parent sync failure succeeds");
        }
        try (Fixture f = new Fixture()) {
            check(f.store.readCandidate() == null, "empty initialized store");
            f.publication.failSync = true;
            failure(NativeSessionStore.Failure.PUBLICATION, NativeSessionStore.Outcome.UNKNOWN, () -> f.store.saveCandidate(ACCOUNT, FIRST));
            f.publication.failSync = false;
            check(Arrays.equals(FIRST, read(f.store)), "first publication failure may leave only valid new candidate");
            f.keys.ignoreDelete = true;
            failure(NativeSessionStore.Failure.KEY_RETIREMENT, () -> f.store.clear(ACCOUNT));
            failure(NativeSessionStore.Failure.INCONSISTENT, () -> f.store.readCandidate());
            f.keys.ignoreDelete = false; f.store.clear(ACCOUNT);
            check(f.keys.values.size() == 1 && f.store.readCandidate() == null, "retry clear recovers silent retirement failure");
        }
        try (Fixture f = new Fixture()) {
            f.store.saveCandidate(ACCOUNT, FIRST); byte[] original = Files.readAllBytes(f.file);
            f.publication.failBefore = true;
            failure(NativeSessionStore.Failure.PUBLICATION, NativeSessionStore.Outcome.UNKNOWN, () -> f.store.saveCandidate(ACCOUNT, SECOND));
            check(Arrays.equals(original, Files.readAllBytes(f.file)) && f.keys.values.size() == 1, "failed rename retains prior file/key");
            check(Arrays.equals(FIRST, read(f.store)), "prior candidate remains usable after pre-rename failure");
            f.publication.failBefore = false; f.keys.failCreate = true;
            failure(NativeSessionStore.Failure.CRYPTO, NativeSessionStore.Outcome.UNKNOWN, () -> f.store.saveCandidate(ACCOUNT, SECOND));
            check(Arrays.equals(FIRST, read(f.store)), "prior candidate remains usable after key creation failure");
        }
        try (Fixture f = new Fixture()) {
            f.store.saveCandidate(ACCOUNT, FIRST); f.publication.failAfter = true;
            failure(NativeSessionStore.Failure.PUBLICATION, NativeSessionStore.Outcome.UNKNOWN, () -> f.store.saveCandidate(ACCOUNT, SECOND));
            failure(NativeSessionStore.Failure.INCONSISTENT, () -> f.store.readCandidate());
            check(f.keys.values.size() == 2, "uncertain rename retains both keys");
            f.publication.failAfter = false; f.store.clear(ACCOUNT);
            check(f.keys.values.size() == 1 && f.store.readCandidate() == null, "explicit clear recovers interrupted retirement");
        }
        try (Fixture f = new Fixture()) {
            f.store.saveCandidate(ACCOUNT, FIRST); f.publication.failSync = true;
            failure(NativeSessionStore.Failure.PUBLICATION, NativeSessionStore.Outcome.UNKNOWN, () -> f.store.saveCandidate(ACCOUNT, SECOND));
            failure(NativeSessionStore.Failure.INCONSISTENT, () -> f.store.readCandidate());
            f.publication.failSync = false; f.store.clear(ACCOUNT);
        }
        try (Fixture f = new Fixture()) {
            f.store.saveCandidate(ACCOUNT, FIRST);
            f.publication.failBefore = true; f.keys.ignoreDelete = true;
            failure(NativeSessionStore.Failure.PUBLICATION, NativeSessionStore.Outcome.UNKNOWN, () -> f.store.saveCandidate(ACCOUNT, SECOND));
            failure(NativeSessionStore.Failure.INCONSISTENT, () -> f.store.readCandidate());
            f.publication.failBefore = false; f.keys.ignoreDelete = false; f.store.clear(ACCOUNT);
            check(f.store.readCandidate() == null, "authenticated clear recovers failed prepublication cleanup");
        }
        for (boolean silent : new boolean[]{false, true}) {
            try (Fixture f = new Fixture()) {
                f.store.saveCandidate(ACCOUNT, FIRST); f.keys.failDelete = !silent; f.keys.ignoreDelete = silent;
                failure(NativeSessionStore.Failure.KEY_RETIREMENT, () -> f.store.saveCandidate(ACCOUNT, SECOND));
                failure(NativeSessionStore.Failure.INCONSISTENT, () -> f.store.readCandidate());
                f.keys.failDelete = false; f.keys.ignoreDelete = false; f.store.clear(ACCOUNT);
                check(f.keys.values.size() == 1 && f.store.readCandidate() == null, "failed retirement supports explicit account-bound clear");
            }
        }
    }
    private static void concurrentInstances() throws Exception {
        try (Fixture f = new Fixture()) {
            ExecutorService executor = Executors.newFixedThreadPool(3);
            try {
                List<Callable<Void>> operations = new ArrayList<>();
                for (int i = 0; i < 12; i++) {
                    final byte[] value = i % 2 == 0 ? FIRST : SECOND;
                    operations.add(() -> {
                        NativeSessionStore store = f.reopen("org.messengpui.nativeapp"); store.saveCandidate(ACCOUNT, value);
                        byte[] actual = read(store);
                        check(Arrays.equals(actual, FIRST) || Arrays.equals(actual, SECOND), "concurrent whole candidate"); return null;
                    });
                }
                for (Future<Void> future : executor.invokeAll(operations)) future.get();
                check(f.keys.values.size() == 1, "serialized instances leave one active generation");
            } finally { executor.shutdownNow(); }
        }
    }
    public static void main(String[] args) throws Exception {
        roundTripAndPrivacy(); accountBindingAndLimits(); corruptionAndReplacement(); failedPublication(); concurrentInstances();
        System.out.println("PASS NativeSessionStore host regressions (" + checks + " checks; real AES-GCM/filesystem; AndroidKeystore runtime untested)");
    }
}
