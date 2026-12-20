package org.messengpui.nativeapp;

/**
 * Whether the sync service should come back by itself after a reboot or an app update. The saved
 * choice is the account the service last ran for; sign-out and the Disconnect action erase it, so a
 * restart never revives a session the person ended. Pure Java so a host test can run it.
 */
final class SyncRestart {
    /** The two calls this class needs from a preference store. */
    interface Store {
        String getString(String key, String fallback);
        void putString(String key, String value);
        void remove(String key);
    }

    static final String KEY = "sync_wanted";

    private SyncRestart() {}

    /** Start only for a saved session record that belongs to the account the service last ran for. */
    static boolean shouldStart(String wantedAccount, boolean recordSaved) {
        return recordSaved && wantedAccount != null && !wantedAccount.isEmpty();
    }

    static boolean shouldStart(Store store, boolean recordSaved) {
        return store != null && shouldStart(store.getString(KEY, null), recordSaved);
    }

    /** The service opened a saved session for this account. */
    static void want(Store store, String account) {
        if (account != null && !account.isEmpty()) store.putString(KEY, account);
    }

    /** Sign-out, or the person disconnected: do not restart. */
    static void clear(Store store) { store.remove(KEY); }
}
