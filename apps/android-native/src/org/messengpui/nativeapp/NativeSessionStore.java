package org.messengpui.nativeapp;

import android.content.Context;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.system.Os;
import android.system.OsConstants;
import java.io.FileDescriptor;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.channels.FileLock;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.nio.file.attribute.PosixFilePermissions;
import java.security.KeyStore;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/** Protected local candidate only. This class neither validates a token remotely nor proves an inbox.
 * Callers validate the candidate's UID/token before save and must not log or persist returned bytes.
 * Requires API 26. No plaintext account or candidate is written, including temporary files.
 */
final class NativeSessionStore {
    static final int MAX_ACCOUNT_BYTES = 128;
    static final int MAX_CANDIDATE_BYTES = 1024 * 1024;
    private static final int MAGIC = 0x4d535331, VERSION = 1, HEADER_BYTES = 40;
    private static final int MAX_ENVELOPE_BYTES = HEADER_BYTES + 2 + MAX_ACCOUNT_BYTES + MAX_CANDIDATE_BYTES + 16;
    private static final String KEY_PREFIX = "messengpui.native.session.v1.";
    /** Separate Keystore namespace so the web session never retires or reads native-candidate keys. */
    static final String WEB_KEY_PREFIX = "messengpui.web.session.v1.";
    /** Own Keystore namespace for the end-to-end chat device-state data key. */
    static final String E2EE_KEY_PREFIX = "messengpui.e2ee.devicekey.v1.";
    private static final Object PROCESS_LOCK = new Object();
    private static final SecureRandom RANDOM = new SecureRandom();
    private final Path directory, destination;
    private final byte[] domain;
    private final String keyPrefix;
    private final Keys keys;
    private final Publication publication;

    enum Failure { INVALID_INPUT, ACCOUNT_MISMATCH, CORRUPT, INCONSISTENT, STORAGE, CRYPTO, PUBLICATION, KEY_RETIREMENT }
    enum Outcome { UNCHANGED, UNKNOWN }
    static final class StoreException extends IOException {
        private static final long serialVersionUID = 1L;
        final Failure failure;
        final Outcome outcome;
        StoreException(Failure failure) { this(failure, Outcome.UNCHANGED); }
        StoreException(Failure failure, Outcome outcome) {
            super("Protected session unavailable: " + failure.name() + "/" + outcome.name());
            this.failure = failure; this.outcome = outcome;
        }
    }
    /** Owns one bounded plaintext buffer. close() clears that buffer; it cannot erase VM/provider copies. */
    static final class Candidate implements AutoCloseable {
        private final String accountId;
        private byte[] bytes;
        Candidate(String accountId, byte[] bytes) { this.accountId = accountId; this.bytes = bytes; }
        String accountId() { return accountId; }
        private synchronized boolean hasCandidate() { return bytes != null && bytes.length != 0; }
        /** Transfers ownership once. The receiver is responsible for the returned buffer's lifetime. */
        synchronized byte[] takeBytes() {
            if (bytes == null) throw new IllegalStateException("Candidate closed");
            byte[] result = bytes; bytes = null; return result;
        }
        @Override public synchronized void close() { if (bytes != null) { Arrays.fill(bytes, (byte) 0); bytes = null; } }
        @Override public String toString() { return "Candidate[redacted]"; }
    }
    interface Keys {
        SecretKey create(String alias) throws Exception;
        SecretKey get(String alias) throws Exception;
        List<String> aliases() throws Exception;
        void delete(String alias) throws Exception;
    }
    interface Publication {
        void replace(Path temporary, Path target) throws Exception;
        void syncDirectory(Path directory) throws Exception;
    }

    NativeSessionStore(Context context) {
        this(context.getNoBackupFilesDir().toPath().resolve("native-session-v1"),
                context.getPackageName(), new AndroidKeys(), new AndroidPublication());
    }
    /** Host seam: production uses the app's noBackup directory and AndroidKeystore exclusively. */
    NativeSessionStore(Path directory, String applicationId, Keys keys, Publication publication) {
        this(directory, applicationId, KEY_PREFIX, keys, publication);
    }
    /** Encrypted Meta web-session cookies. Distinct directory, AAD domain and Keystore aliases. */
    static NativeSessionStore forWebSession(Context context) {
        return forWebSession(context, Accounts.read(context.getNoBackupFilesDir()).open);
    }
    /** That of one account, whether it is the open one or not. */
    static NativeSessionStore forWebSession(Context context, String account) {
        return forWebSession(context, Accounts.read(context.getNoBackupFilesDir()).slotOf(account));
    }
    /** Each slot of {@link Accounts} has all of these for itself. The first is as it was with one account. */
    static NativeSessionStore forWebSession(Context context, int slot) {
        return new NativeSessionStore(context.getNoBackupFilesDir().toPath().resolve("web-session-v1" + part(slot)),
                context.getPackageName() + "/web-session" + part(slot), prefix(slot, WEB_KEY_PREFIX), new AndroidKeys(), new AndroidPublication());
    }
    private static String part(int slot) { return slot == 0 ? "" : "-" + slot; }
    /** No prefix is the beginning of another, or a store would take the other's keys for its own. */
    static String prefix(int slot, String first) { return slot == 0 ? first : "slot" + slot + "." + first; }
    /** The random data key that encrypts the end-to-end chat device state. Distinct directory, AAD
     * domain and Keystore aliases from the web session, so neither can read or retire the other's key. */
    static NativeSessionStore forE2eeDeviceKey(Context context, String account) {
        return forE2eeDeviceKey(context, Accounts.read(context.getNoBackupFilesDir()).slotOf(account));
    }
    static NativeSessionStore forE2eeDeviceKey(Context context, int slot) {
        return new NativeSessionStore(context.getNoBackupFilesDir().toPath().resolve("e2ee-key-v1" + part(slot)),
                context.getPackageName() + "/e2ee-device-key" + part(slot), prefix(slot, E2EE_KEY_PREFIX), new AndroidKeys(), new AndroidPublication());
    }
    NativeSessionStore(Path directory, String applicationId, String keyPrefix, Keys keys, Publication publication) {
        if (directory == null || applicationId == null || applicationId.isEmpty() || keyPrefix == null || keyPrefix.isEmpty()
                || keys == null || publication == null)
            throw new IllegalArgumentException("Missing protected session dependency");
        this.directory = directory; this.destination = directory.resolve("candidate.bin");
        this.domain = ("NativeSessionStore/v1/" + applicationId).getBytes(StandardCharsets.UTF_8);
        this.keyPrefix = keyPrefix; this.keys = keys; this.publication = publication;
    }

    /** Existing state must belong to accountId. Account switches require an explicit clear first.
     * A failure after rename may leave the new local candidate on disk; callers must not infer
     * durability from that exception. Multiple retained generations always fail closed on read.
     */
    void saveCandidate(String accountId, byte[] rawCandidate) throws StoreException {
        byte[] account = accountBytes(accountId);
        if (rawCandidate == null || rawCandidate.length == 0 || rawCandidate.length > MAX_CANDIDATE_BYTES)
            throw new StoreException(Failure.INVALID_INPUT);
        // Snapshot the caller's mutable buffer before entering any persistence operation.
        byte[] candidate = rawCandidate.clone();
        try { locked(() -> { save(accountId, account, candidate, false); return null; }); }
        finally { Arrays.fill(candidate, (byte) 0); }
    }
    /** Process-restart restore remains local candidate evidence, including its encrypted account. */
    Candidate readCandidate() throws StoreException { return locked(() -> visible(read(null, true))); }
    /** Null means no local candidate. Every malformed, replaced, or incomplete state fails closed. */
    Candidate readCandidate(String expectedAccountId) throws StoreException {
        accountBytes(expectedAccountId);
        return locked(() -> visible(read(expectedAccountId, true)));
    }
    /** Replaces the candidate with an account-bound encrypted empty tombstone. Its remaining key
     * permits authenticated cleanup retries after interrupted retirement; no token remains usable.
     */
    void clear(String expectedAccountId) throws StoreException {
        byte[] account = accountBytes(expectedAccountId);
        locked(() -> { save(expectedAccountId, account, new byte[0], true); return null; });
    }
    private static Candidate visible(Candidate candidate) {
        if (candidate != null && !candidate.hasCandidate()) { candidate.close(); return null; }
        return candidate;
    }

    private void save(String accountId, byte[] account, byte[] candidate, boolean clearing) throws StoreException {
        Candidate current = read(clearing ? accountId : null, !clearing);
        if (current == null && clearing) return;
        if (current != null) {
            boolean wrongAccount = !clearing && current.hasCandidate() && !accountId.equals(current.accountId());
            current.close();
            if (wrongAccount) throw new StoreException(Failure.ACCOUNT_MISMATCH);
        }
        List<String> previous = aliases();
        byte[] before = readEnvelope();
        byte[] generation = new byte[16]; RANDOM.nextBytes(generation);
        String alias = alias(generation);
        Path temporary = null;
        byte[] plaintext = null, encoded = null;
        boolean keyCreationAttempted = false, publicationAttempted = false, published = false;
        Failure failure = Failure.CRYPTO;
        try {
            keyCreationAttempted = true;
            SecretKey key = keys.create(alias);
            ByteBuffer plain = ByteBuffer.allocate(2 + account.length + candidate.length);
            plain.putShort((short) account.length).put(account).put(candidate); plaintext = plain.array();
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.ENCRYPT_MODE, key);
            byte[] nonce = cipher.getIV();
            if (nonce == null || nonce.length != 12) throw new StoreException(Failure.CRYPTO);
            byte[] header = ByteBuffer.allocate(HEADER_BYTES).putInt(MAGIC).putInt(VERSION)
                    .put(generation).put(nonce).putInt(plaintext.length + 16).array();
            cipher.updateAAD(domain); cipher.updateAAD(header);
            byte[] ciphertext = cipher.doFinal(plaintext);
            encoded = ByteBuffer.allocate(header.length + ciphertext.length).put(header).put(ciphertext).array();
            failure = Failure.STORAGE;
            temporary = Files.createTempFile(directory, "candidate-", ".pending",
                    PosixFilePermissions.asFileAttribute(PosixFilePermissions.fromString("rw-------")));
            try (FileChannel output = FileChannel.open(temporary, StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS)) {
                ByteBuffer buffer = ByteBuffer.wrap(encoded);
                while (buffer.hasRemaining()) output.write(buffer);
                output.force(true);
            }
            failure = Failure.PUBLICATION; publicationAttempted = true;
            publication.replace(temporary, destination); published = true;
            publication.syncDirectory(directory);
            failure = Failure.KEY_RETIREMENT;
            for (String old : previous) keys.delete(old);
            // Never report success if a provider silently failed to retire an old generation.
            List<String> remaining = aliases();
            if (remaining.size() != 1 || !remaining.contains(alias)) throw new StoreException(failure);
        } catch (StoreException e) { throw new StoreException(e.failure, keyCreationAttempted ? Outcome.UNKNOWN : Outcome.UNCHANGED); }
        catch (Exception e) { throw new StoreException(failure, keyCreationAttempted ? Outcome.UNKNOWN : Outcome.UNCHANGED); }
        finally {
            if (plaintext != null) Arrays.fill(plaintext, (byte) 0);
            if (!published) {
                // A rename may have completed before throwing. Retain its key if publication is uncertain.
                boolean safeToRetire = !publicationAttempted;
                if (publicationAttempted) {
                    try {
                        byte[] now = readEnvelope();
                        safeToRetire = before == null ? now == null : now != null && MessageDigest.isEqual(before, now);
                    } catch (StoreException ignored) { /* Preserve both keys and fail closed on the next read. */ }
                }
                if (safeToRetire) {
                    try { keys.delete(alias); }
                    catch (Exception ignored) { /* Any remaining extra key makes later reads fail closed. */ }
                }
            }
            if (temporary != null) try { Files.deleteIfExists(temporary); } catch (IOException ignored) { /* Ciphertext only. */ }
        }
    }

    private Candidate read(String expectedAccount, boolean requireSingleKey) throws StoreException {
        byte[] encoded = readEnvelope();
        List<String> active = aliases();
        if (encoded == null) {
            if (!active.isEmpty()) throw new StoreException(Failure.INCONSISTENT);
            return null;
        }
        byte[] plaintext = null;
        try {
            ByteBuffer input = ByteBuffer.wrap(encoded);
            if (input.getInt() != MAGIC || input.getInt() != VERSION) throw new StoreException(Failure.CORRUPT);
            byte[] generation = new byte[16], nonce = new byte[12]; input.get(generation).get(nonce);
            int length = input.getInt();
            if (length != input.remaining() || length < 19) throw new StoreException(Failure.CORRUPT);
            String alias = alias(generation);
            if (!active.contains(alias) || (requireSingleKey && active.size() != 1))
                throw new StoreException(Failure.INCONSISTENT);
            SecretKey key = keys.get(alias);
            if (key == null) throw new StoreException(Failure.INCONSISTENT);
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(128, nonce));
            cipher.updateAAD(domain); cipher.updateAAD(Arrays.copyOf(encoded, HEADER_BYTES));
            plaintext = cipher.doFinal(encoded, HEADER_BYTES, length);
            ByteBuffer plain = ByteBuffer.wrap(plaintext);
            int accountLength = Short.toUnsignedInt(plain.getShort());
            if (accountLength == 0 || accountLength > MAX_ACCOUNT_BYTES || accountLength > plain.remaining())
                throw new StoreException(Failure.CORRUPT);
            byte[] storedAccount = new byte[accountLength]; plain.get(storedAccount);
            String storedId = new String(storedAccount, StandardCharsets.UTF_8);
            if (!MessageDigest.isEqual(storedAccount, accountBytes(storedId))) throw new StoreException(Failure.CORRUPT);
            if (expectedAccount != null && !MessageDigest.isEqual(storedAccount, accountBytes(expectedAccount)))
                throw new StoreException(Failure.ACCOUNT_MISMATCH);
            if (plain.remaining() > MAX_CANDIDATE_BYTES) throw new StoreException(Failure.CORRUPT);
            byte[] raw = new byte[plain.remaining()]; plain.get(raw);
            return new Candidate(storedId, raw);
        } catch (StoreException e) { throw e; }
        catch (Exception e) { throw new StoreException(Failure.CORRUPT); }
        finally { if (plaintext != null) Arrays.fill(plaintext, (byte) 0); }
    }

    /** Whether a saved record file exists. It opens nothing, so it needs no Keystore and no unlocked phone. */
    boolean hasRecord() { return Files.exists(destination, LinkOption.NOFOLLOW_LINKS); }

    private byte[] readEnvelope() throws StoreException {
        try {
            if (Files.notExists(destination, LinkOption.NOFOLLOW_LINKS)) return null;
            try (FileChannel input = FileChannel.open(destination, StandardOpenOption.READ, LinkOption.NOFOLLOW_LINKS)) {
                long size = input.size();
                if (size < HEADER_BYTES + 19 || size > MAX_ENVELOPE_BYTES) throw new StoreException(Failure.CORRUPT);
                ByteBuffer bytes = ByteBuffer.allocate((int) size);
                while (bytes.hasRemaining()) if (input.read(bytes) < 0) throw new StoreException(Failure.CORRUPT);
                if (input.read(ByteBuffer.allocate(1)) != -1) throw new StoreException(Failure.CORRUPT);
                return bytes.array();
            }
        } catch (StoreException e) { throw e; }
        catch (Exception e) { throw new StoreException(Failure.STORAGE); }
    }
    private List<String> aliases() throws StoreException {
        try {
            List<String> result = new ArrayList<>();
            for (String name : keys.aliases()) if (name.startsWith(keyPrefix)) result.add(name);
            Collections.sort(result); return result;
        } catch (Exception e) { throw new StoreException(Failure.CRYPTO); }
    }
    private interface Work<T> { T run() throws StoreException; }
    private <T> T locked(Work<T> work) throws StoreException {
        synchronized (PROCESS_LOCK) {
            boolean workStarted = false;
            try {
                if (Files.notExists(directory, LinkOption.NOFOLLOW_LINKS)) {
                    Files.createDirectory(directory, PosixFilePermissions.asFileAttribute(PosixFilePermissions.fromString("rwx------")));
                }
                if (!Files.isDirectory(directory, LinkOption.NOFOLLOW_LINKS)) throw new StoreException(Failure.STORAGE);
                Files.setPosixFilePermissions(directory, PosixFilePermissions.fromString("rwx------"));
                // Repeat even after a prior failed create+sync so retries establish parent durability.
                publication.syncDirectory(directory.getParent());
                try (FileChannel lockFile = FileChannel.open(directory.resolve("store.lock"),
                        new HashSet<>(Arrays.asList(StandardOpenOption.CREATE, StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS)),
                        PosixFilePermissions.asFileAttribute(PosixFilePermissions.fromString("rw-------")));
                     FileLock lock = lockFile.lock()) {
                    if (!lock.isValid()) throw new StoreException(Failure.STORAGE);
                    workStarted = true;
                    return work.run();
                }
            } catch (StoreException e) { throw e; }
            catch (Exception e) { throw new StoreException(Failure.STORAGE, workStarted ? Outcome.UNKNOWN : Outcome.UNCHANGED); }
        }
    }
    private static byte[] accountBytes(String accountId) throws StoreException {
        if (accountId == null || accountId.isEmpty()) throw new StoreException(Failure.INVALID_INPUT);
        byte[] bytes = accountId.getBytes(StandardCharsets.UTF_8);
        if (bytes.length > MAX_ACCOUNT_BYTES) throw new StoreException(Failure.INVALID_INPUT);
        for (int i = 0; i < accountId.length(); i++)
            if (accountId.charAt(i) < 33 || accountId.charAt(i) > 126) throw new StoreException(Failure.INVALID_INPUT);
        return bytes;
    }
    private String alias(byte[] generation) {
        StringBuilder result = new StringBuilder(keyPrefix);
        for (byte value : generation) result.append(Character.forDigit((value >>> 4) & 15, 16)).append(Character.forDigit(value & 15, 16));
        return result.toString();
    }
    private static final class AndroidKeys implements Keys {
        private KeyStore store() throws Exception { KeyStore store = KeyStore.getInstance("AndroidKeyStore"); store.load(null); return store; }
        public SecretKey create(String alias) throws Exception {
            if (store().containsAlias(alias)) throw new IOException("Session key collision");
            KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
            generator.init(new KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256).setRandomizedEncryptionRequired(true).build());
            return generator.generateKey();
        }
        public SecretKey get(String alias) throws Exception { return (SecretKey) store().getKey(alias, null); }
        public List<String> aliases() throws Exception { return Collections.list(store().aliases()); }
        public void delete(String alias) throws Exception { KeyStore store = store(); store.deleteEntry(alias); if (store.containsAlias(alias)) throw new IOException("Session key retained"); }
    }
    private static final class AndroidPublication implements Publication {
        public void replace(Path temporary, Path target) throws Exception {
            Files.move(temporary, target, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
        }
        public void syncDirectory(Path directory) throws Exception {
            FileDescriptor fd = Os.open(directory.toString(), OsConstants.O_RDONLY, 0);
            try { Os.fsync(fd); } finally { Os.close(fd); }
        }
    }
}
