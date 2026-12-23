package org.messengpui.nativeapp;

import android.content.Context;
import android.content.SharedPreferences;
import android.os.Build;
import android.os.SystemClock;
import java.io.File;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;

/** The "Save photos" switch, off by default, and what {@link PhotoSaver} needs of the phone. Android 10 and later. */
final class SavePhotos implements PhotoSaver.Phone {
    private static final String STORE = "save-photos", SINCE = "since", SAVED = "saved";
    /** One thread for the whole process, so that two screens cannot save one picture twice. */
    private static final ThreadPoolExecutor WORKER = new ThreadPoolExecutor(1, 1, 10, TimeUnit.SECONDS,
            new ArrayBlockingQueue<Runnable>(8));
    static { WORKER.allowCoreThreadTimeOut(true); }

    private final Context context;
    private final String account, inbox;

    private SavePhotos(Context context, String account) {
        this.context = context.getApplicationContext();
        this.account = account;
        this.inbox = new File(context.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getPath();
    }

    static PhotoSaver saver(Context context, String account, java.util.concurrent.Executor main) {
        return new PhotoSaver(new SavePhotos(context, account), account, WORKER, main);
    }

    static boolean supported() { return Build.VERSION.SDK_INT >= 29; }

    private static SharedPreferences preferences(Context context) {
        return context.getSharedPreferences(STORE, Context.MODE_PRIVATE);
    }

    static boolean on(Context context) { return supported() && preferences(context).getLong(SINCE, -1) >= 0; }

    /** Turning it on starts from now: nothing already in a chat is saved. */
    static void choose(Context context, boolean on) {
        SharedPreferences.Editor edit = preferences(context).edit();
        if (on && supported()) edit.putLong(SINCE, System.currentTimeMillis());
        else edit.remove(SINCE);
        edit.apply();
    }

    /** Sign-out: the next account starts with it off. */
    static void forget(Context context) { preferences(context).edit().clear().apply(); }

    @Override public long since() { return supported() ? preferences(context).getLong(SINCE, -1) : -1; }

    @Override public boolean hidden() {
        return MessengerSyncState.signingOut || AppLock.PROCESS.locked(LockGate.on(context),
                SystemClock.elapsedRealtime(), LockGate.after(context));
    }

    @Override public boolean savable(String thread, String messageId, long since) {
        try { return NativeGallery.savableNative(inbox, account, thread, messageId, since); }
        catch (RuntimeException | LinkageError unavailable) { return false; }
    }

    @android.annotation.TargetApi(29)
    @Override public boolean save(byte[] data, String name, String mime) {
        return supported() && ViewerActions.saveToGallery(context.getContentResolver(), MediaData.of(data), name, mime);
    }

    @Override public String saved() { return preferences(context).getString(SAVED, ""); }

    @Override public void saved(String lines) { preferences(context).edit().putString(SAVED, lines).apply(); }
}
