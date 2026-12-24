package org.messengpui.nativeapp;

import android.content.Context;
import android.content.SharedPreferences;
import android.os.PowerManager;

import java.util.Collections;
import java.util.List;
import java.util.function.Supplier;

/**
 * "See when others are active", on this device: tells the session once a status poll what may be
 * asked, and keeps what it has been told. Main thread.
 */
final class ChatPresence {
    private static final String KEY = "see_active";
    /** The newest of any screen, for a list opened from elsewhere, such as New message. */
    private static volatile Presence latest = Presence.NONE;

    private final Context context;
    private final DataSaver saver;
    private long session, version = -1;

    ChatPresence(Context context) {
        this.context = context.getApplicationContext();
        this.saver = new DataSaver(context);
    }

    static Presence latest() { return latest; }

    /** On unless turned off here. */
    static boolean chosen(Context context) { return preferences(context).getBoolean(KEY, true); }

    /**
     * Whether others' status is asked for and shown: as chosen here, and never while the account's own
     * Active Status is known to be off, as on Messenger. Not known is as chosen.
     */
    static boolean shown(Context context) {
        return chosen(context) && ActiveStatus.state(MessengerSyncState.get().handle) != ActiveStatus.State.OFF;
    }

    static void choose(Context context, boolean on) {
        preferences(context).edit().putBoolean(KEY, on).apply();
        if (on) return;
        // What was held is dropped now, whether or not a chat screen is polling.
        latest = Presence.NONE;
        long handle = MessengerSyncState.get().handle;
        if (handle != 0) NativeWebSession.presenceNative(handle, false, false, new String[0]);
    }

    private static SharedPreferences preferences(Context context) {
        return context.getSharedPreferences("presence", Context.MODE_PRIVATE);
    }


    /**
     * @param front whether the screen asking is resumed
     * @param chats the chats on screen and the open one, read only when they may be asked about
     */
    void tick(long handle, boolean front, boolean connected, Supplier<List<String>> chats) {
        if (handle == 0) {
            drop();
            return;
        }
        boolean on = shown(context);
        boolean may = on && Presence.mayAsk(front, connected, saver.sparing(), batterySaver());
        List<String> wanted = may ? chats.get() : Collections.<String>emptyList();
        long now = NativeWebSession.presenceNative(handle, on, may, wanted.toArray(new String[0]));
        if (!on || now < 0) {
            drop();
            return;
        }
        if (handle != session || now != version) {
            session = handle;
            version = now;
            latest = Presence.of(NativeWebSession.presenceSnapshotNative(handle));
        }
    }

    /** The screen has gone: nothing more is asked for it. */
    void pause(long handle) {
        if (handle != 0) NativeWebSession.presenceNative(handle, shown(context), false, new String[0]);
    }

    private void drop() {
        latest = Presence.NONE;
        version = -1;
    }

    private boolean batterySaver() {
        PowerManager power = context.getSystemService(PowerManager.class);
        try { return power != null && power.isPowerSaveMode(); }
        catch (RuntimeException unavailable) { return false; }
    }
}
