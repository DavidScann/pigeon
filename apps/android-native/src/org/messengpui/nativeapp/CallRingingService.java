package org.messengpui.nativeapp;

import android.app.Service;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.os.Binder;
import android.os.IBinder;

/**
 * Opens the {@link CallCarrier} while a call rings, in the process of calls. A page of Meta's needs seconds to open and
 * Meta repeats a ring only now and then, so a page opened by the tap on "Answer" would keep the caller waiting.
 */
public final class CallRingingService extends Service {
    private static final ServiceConnection BOUND = new ServiceConnection() {
        @Override public void onServiceConnected(ComponentName name, IBinder service) {}
        @Override public void onServiceDisconnected(ComponentName name) {}
    };
    private static boolean bound;

    /** From the main process, for as long as the call rings. */
    static synchronized void begin(Context context, String account, String peer, String token, boolean video) {
        if (bound) return;
        Intent browser = new Intent(context, CallRingingService.class)
                .putExtra(CallActivity.EXTRA_ACCOUNT, account).putExtra(CallActivity.EXTRA_PEER, peer)
                .putExtra(CallActivity.EXTRA_TOKEN, token).putExtra(CallActivity.EXTRA_VIDEO, video);
        try { bound = context.getApplicationContext().bindService(browser, BOUND, BIND_AUTO_CREATE); }
        catch (RuntimeException refused) { /* The call screen opens it then. */ }
    }

    static synchronized void end(Context context) {
        if (!bound) return;
        bound = false;
        context.getApplicationContext().unbindService(BOUND);
    }

    /** From the main process: the caller is told no, also after the ringing here has stopped. */
    static void decline(Context context) {
        if (!bound) return;
        try { context.startService(new Intent(context, CallRingingService.class)); }
        catch (RuntimeException refused) { /* The caller hears it ring until it gives up. */ }
    }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        if (!CallCarrier.decline(this::stopSelf)) stopSelf();
        return START_NOT_STICKY;
    }

    @Override public IBinder onBind(Intent intent) {
        String token = intent.getStringExtra(CallActivity.EXTRA_TOKEN);
        CallCarrier.elsewhere = () -> CallActivity.tell(this, MessengerSyncService.ACTION_JOINED_CALL, token);
        CallCarrier.open(this, String.valueOf(intent.getStringExtra(CallActivity.EXTRA_ACCOUNT)),
                String.valueOf(intent.getStringExtra(CallActivity.EXTRA_PEER)), false, true,
                intent.getBooleanExtra(CallActivity.EXTRA_VIDEO, false));
        return new Binder();
    }

    @Override public void onDestroy() {
        super.onDestroy();
        // Nobody answered. Where a call screen has the browser, it goes with that.
        if (CallCarrier.unused() && CallActivity.current == null) CallCarrier.closeOnly(CallActivity::gone);
    }
}
