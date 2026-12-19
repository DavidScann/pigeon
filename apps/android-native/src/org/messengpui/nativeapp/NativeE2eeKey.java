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

    /** Forgets the key. Without it the device-state file can no longer be read. */
    static void discard(NativeSessionStore store, String accountId) throws NativeSessionStore.StoreException {
        store.clear(accountId);
    }
}
