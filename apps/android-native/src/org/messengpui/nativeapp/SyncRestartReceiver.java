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
            SyncRestart.Store store = store(app.getSharedPreferences(MessengerSyncService.PREFERENCES, Context.MODE_PRIVATE));
            if (!SyncRestart.shouldStart(store, NativeSessionStore.forWebSession(app).hasRecord())) return;
            MessengerSyncService.start(app);
        } catch (RuntimeException e) {
            // Not allowed to start from here (Android 12+ limits) or storage unreadable: stay stopped.
            MessengerSyncState.set(MessengerSyncState.IDLE);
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
