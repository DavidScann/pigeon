package org.messengpui.nativeapp;

import java.security.SecureRandom;
import java.util.Arrays;

/**
 * The 32-byte data key for the end-to-end chat device state. It lives only in its own
 * {@link NativeSessionStore} namespace and is handed to Rust when a session starts.
 * Callers zero the returned array after use.
 */
final class NativeE2eeKey {
    static final int KEY_BYTES = 32;
    private static final SecureRandom RANDOM = new SecureRandom();

    private NativeE2eeKey() {}

    /**
     * Returns the account's key, creating and saving a random one when none exists. A stored
     * record of the wrong size is an error, never replaced: a new key would orphan the state.
     */
    static byte[] loadOrCreate(NativeSessionStore store, String accountId) throws NativeSessionStore.StoreException {
        try (NativeSessionStore.Candidate existing = store.readCandidate(accountId)) {
            if (existing != null) {
                byte[] key = existing.takeBytes();
                if (key.length == KEY_BYTES) return key;
                Arrays.fill(key, (byte) 0);
                throw new NativeSessionStore.StoreException(NativeSessionStore.Failure.CORRUPT);
            }
        }
        byte[] key = new byte[KEY_BYTES];
        RANDOM.nextBytes(key);
        try {
            store.saveCandidate(accountId, key);
        } catch (NativeSessionStore.StoreException e) {
            Arrays.fill(key, (byte) 0);
            throw e;
        }
        return key;
    }

    /** File name of the encrypted device state; the Rust store uses the same name. */
    static String stateFileName(String accountId) { return "e2ee-device-" + accountId + ".bin"; }

    /**
     * Deletes the device-state file and any half-written temporary beside it. Rust already erases them
     * when a session ran; this covers a session that never started. True when neither file remains.
     */
    static boolean eraseStateFiles(java.io.File directory, String accountId) {
        if (accountId == null || !accountId.matches("[0-9]{1,32}")) return false;
        boolean clean = true;
        for (String name : new String[] { stateFileName(accountId), stateFileName(accountId) + ".tmp" }) {
            java.io.File file = new java.io.File(directory, name);
            if (file.exists() && !file.delete()) clean = false;
        }
        java.io.File[] descriptors = directory.listFiles((dir, name) -> name.startsWith("media-" + accountId + "-")
                || name.startsWith("draft-" + accountId + "-v1-"));
        if (descriptors == null && directory.exists()) clean = false;
        if (descriptors != null) for (java.io.File file : descriptors) if (!file.delete()) clean = false;
        return clean;
    }

    /** Forgets the key. Without it the device-state file can no longer be read. */
    static void discard(NativeSessionStore store, String accountId) throws NativeSessionStore.StoreException {
        store.clear(accountId);
    }
}
