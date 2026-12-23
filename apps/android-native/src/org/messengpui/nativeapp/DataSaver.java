package org.messengpui.nativeapp;

import android.content.Context;
import android.content.SharedPreferences;
import android.net.ConnectivityManager;
import android.os.SystemClock;

/**
 * Whether to spare the network now, and what that changes about each download the app would start by
 * itself. What the person taps to see is fetched as ever, and nothing sent changes.
 *
 * <p>It spares on a metered network while the setting here, or Android's own Data Saver for this app,
 * is on. The rules are pure so that a host test can drive them; only the two questions to Android are not.
 *
 * <p>Implementation choice: which downloads wait is this client's own, not a capture of Messenger.
 */
final class DataSaver {
    private static final String KEY = "data_saver";
    /** How long one answer about the network is used. Rows ask while scrolling. */
    private static final long CHECK_MS = 2_000;

    private final Context context;
    private volatile boolean sparing;
    private volatile long checkedAt = -CHECK_MS;

    DataSaver(Context context) { this.context = context.getApplicationContext(); }

    static boolean sparing(boolean chosen, boolean androidSaver, boolean metered) {
        return (chosen || androidSaver) && metered;
    }

    /**
     * Whether a chat row starts a fetch for its picture.
     *
     * @param small a small version is already held
     * @param local the small version came with the message, so reading it asks nothing of the network
     * @param hasFull this kind of attachment is shown whole once it is there
     * @param held the network is spared and this one has not been asked for
     */
    static boolean starts(boolean small, boolean local, boolean hasFull, boolean held) {
        return small ? local && hasFull && !held : local || !held;
    }

    /** Whether a saved profile picture that has grown old is asked for again. */
    static boolean refreshes(boolean sparing, boolean stale) { return stale && !sparing; }

    /** How many rows from the end of what is saved the reader may be when older rows are asked for. */
    static int reach(boolean sparing, int ahead) { return sparing ? 0 : ahead; }

    static boolean chosen(Context context) { return preferences(context).getBoolean(KEY, false); }

    static void choose(Context context, boolean on) { preferences(context).edit().putBoolean(KEY, on).apply(); }

    private static SharedPreferences preferences(Context context) {
        return context.getSharedPreferences("data-saver", Context.MODE_PRIVATE);
    }

    /** Android's Data Saver is on and this app is not exempt from it. */
    static boolean androidSaver(Context context) {
        ConnectivityManager network = context.getSystemService(ConnectivityManager.class);
        try {
            return network != null && network.getRestrictBackgroundStatus()
                    == ConnectivityManager.RESTRICT_BACKGROUND_STATUS_ENABLED;
        } catch (RuntimeException unavailable) { return false; }
    }

    /** Whether the network in use is one Android counts as metered. Unknown counts as not. */
    static boolean metered(Context context) {
        ConnectivityManager network = context.getSystemService(ConnectivityManager.class);
        try { return network != null && network.isActiveNetworkMetered(); }
        catch (RuntimeException unavailable) { return false; }
    }

    /** Safe on any thread. */
    boolean sparing() {
        long now = SystemClock.elapsedRealtime();
        if (now - checkedAt < CHECK_MS) return sparing;
        ConnectivityManager network = context.getSystemService(ConnectivityManager.class);
        boolean metered = false;
        try { metered = network != null && network.isActiveNetworkMetered(); }
        catch (RuntimeException unavailable) { /* Unknown: load as usual. */ }
        sparing = sparing(chosen(context), androidSaver(context), metered);
        checkedAt = now;
        return sparing;
    }
}
