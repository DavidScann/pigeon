package org.messengpui.nativeapp;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;

/** Brings message sync back after the phone restarts or the app is updated, for a signed-in account only. */
public final class SyncRestartReceiver extends BroadcastReceiver {
    @Override public void onReceive(Context context, Intent intent) {
        String action = intent == null ? null : intent.getAction();
        if (!Intent.ACTION_BOOT_COMPLETED.equals(action) && !Intent.ACTION_MY_PACKAGE_REPLACED.equals(action)) return;
        try {
            Context app = context.getApplicationContext();
            ReminderReceiver.restore(app);
            if (!wanted(app)) return;
            MessengerSyncService.start(app);
        } catch (RuntimeException e) {
            // Not allowed to start from here (Android 12+ limits) or storage unreadable: stay stopped.
            MessengerSyncState.set(MessengerSyncState.IDLE);
        }
    }

    /** A routing hint only. The service opens and validates the saved account. */
    static boolean wanted(Context context) {
        try {
            String owner = context.getSharedPreferences(MessengerSyncService.PREFERENCES, Context.MODE_PRIVATE)
                    .getString(SyncRestart.KEY, null);
            return owner != null && SyncRestart.shouldStart(owner, NativeSessionStore.forWebSession(context).hasRecord());
        } catch (RuntimeException unavailable) {
            return false;
        }
    }

    static SyncRestart.Store store(final SharedPreferences preferences) {
        return new SyncRestart.Store() {
            @Override public String getString(String key, String fallback) { return preferences.getString(key, fallback); }
            @Override public void putString(String key, String value) { preferences.edit().putString(key, value).apply(); }
            @Override public void remove(String key) { preferences.edit().remove(key).apply(); }
        };
    }
}
