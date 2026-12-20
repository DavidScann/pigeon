package org.messengpui.nativeapp;

import android.content.SharedPreferences;

/**
 * The per-account "Allow sending (beta)" choice. It is off until the person turns it on, it is kept
 * per account and gates outgoing messages, reactions and plain read marks.
 */
final class NativeSendSetting {
    /** The two calls this class needs from a preference store, so a host test can stand in for Android. */
    interface Store {
        boolean getBoolean(String key, boolean fallback);
        void putBoolean(String key, boolean value);
    }

    private NativeSendSetting() {}

    static Store of(final SharedPreferences preferences) {
        return new Store() {
            @Override public boolean getBoolean(String key, boolean fallback) { return preferences.getBoolean(key, fallback); }
            @Override public void putBoolean(String key, boolean value) { preferences.edit().putBoolean(key, value).apply(); }
        };
    }

    /** The key for one account, or null when the account is not a plain decimal ID. */
    static String key(String account) {
        if (account == null || account.isEmpty() || account.length() > 32) return null;
        for (int i = 0; i < account.length(); i++) if (account.charAt(i) < '0' || account.charAt(i) > '9') return null;
        return "allow_send." + account;
    }

    /** False unless this account was switched on. An unknown account is never allowed. */
    static boolean allowed(Store store, String account) {
        String key = key(account);
        return store != null && key != null && store.getBoolean(key, false);
    }

    static String activityKey(String account) {
        return key(account) == null ? null : "share_activity." + account;
    }

    static boolean sharesActivity(Store store, String account) {
        String key = activityKey(account);
        return key != null && store != null && store.getBoolean(key, false);
    }

    static void shareActivity(Store store, String account, boolean on) {
        String key = activityKey(account);
        if (key != null && store != null) store.putBoolean(key, on);
    }

    static void set(Store store, String account, boolean on) {
        String key = key(account);
        if (store != null && key != null) store.putBoolean(key, on);
    }
}
