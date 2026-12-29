package org.messengpui.nativeapp;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Person;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.graphics.drawable.Icon;
import android.os.Build;
import android.os.IBinder;

/** Keeps a call and its microphone while other apps are in front, and shows it with a way to end it. */
public final class CallService extends Service {
    private static final String CHANNEL = "call", ACTION_END = "end", EXTRA_NAME = "name", EXTRA_SINCE = "since";
    private static final int ID = 7301;

    /**
     * Also run again once the camera is allowed, which the service has to name to Android too.
     *
     * @param since when the other person came, or 0
     */
    static boolean start(Context context, String name, long since) {
        try {
            context.startForegroundService(new Intent(context, CallService.class).putExtra(EXTRA_NAME, name).putExtra(EXTRA_SINCE, since));
            return true;
        } catch (RuntimeException refused) { return false; }
    }

    /** Whether a call is under way, asked from any process. */
    static boolean busy(Context context) {
        try {
            for (android.service.notification.StatusBarNotification shown : context.getSystemService(NotificationManager.class).getActiveNotifications())
                if (shown.getId() == ID && shown.getTag() == null) return true;
        } catch (RuntimeException unavailable) { /* As if there were none. */ }
        return false;
    }

    /** This process stopped it, as a call was over. The next call may have begun by the time it goes. */
    private static boolean stopped;

    static void stop(Context context) { stopped = context.stopService(new Intent(context, CallService.class)); }

    /** From now on it shows how long the call has lasted. */
    static void talking(Context context, String name, long since) {
        context.getSystemService(NotificationManager.class).notify(ID, notice(context, name, since));
    }

    /** Stopped from elsewhere in the app, as when signing out: the call ends with it. */
    @Override public void onDestroy() {
        super.onDestroy();
        boolean ours = stopped;
        stopped = false;
        CallActivity call = CallActivity.current;
        if (call != null && !ours) call.hangUp();
    }

    @Override public IBinder onBind(Intent intent) { return null; }

    @Override public int onStartCommand(Intent intent, int flags, int id) {
        CallActivity call = CallActivity.current;
        if (intent != null && ACTION_END.equals(intent.getAction())) {
            if (call != null) call.hangUp(); else stopSelf();
            return START_NOT_STICKY;
        }
        String name = intent == null ? null : intent.getStringExtra(EXTRA_NAME);
        try {
            Notification notice = notice(this, name == null ? "Pigeon call" : name, intent == null ? 0 : intent.getLongExtra(EXTRA_SINCE, 0));
            boolean camera = checkSelfPermission(android.Manifest.permission.CAMERA) == android.content.pm.PackageManager.PERMISSION_GRANTED;
            if (Build.VERSION.SDK_INT >= 30) startForeground(ID, notice, ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
                    | (camera ? ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA : 0));
            else startForeground(ID, notice);
        } catch (RuntimeException refused) { stopSelf(); }
        return START_NOT_STICKY;
    }

    private static Notification notice(Context context, String name, long since) {
        NotificationChannel channel = new NotificationChannel(CHANNEL, "Ongoing calls", NotificationManager.IMPORTANCE_DEFAULT);
        channel.setSound(null, null); // The call itself is heard.
        channel.enableVibration(false);
        channel.setShowBadge(false);
        context.getSystemService(NotificationManager.class).createNotificationChannel(channel);
        PendingIntent open = PendingIntent.getActivity(context, 0, new Intent(context, CallActivity.class)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE);
        PendingIntent end = PendingIntent.getService(context, 0, new Intent(context, CallService.class).setAction(ACTION_END),
                PendingIntent.FLAG_IMMUTABLE);
        // Nobody is rung for a group.
        String before = CallActivity.current != null && CallActivity.current.group ? "Connecting…" : "Calling…";
        Notification.Builder notice = new Notification.Builder(context, CHANNEL).setSmallIcon(android.R.drawable.stat_sys_phone_call)
                .setContentTitle(name).setContentText(since == 0 ? before : "Ongoing call").setContentIntent(open).setOngoing(true)
                .setCategory(Notification.CATEGORY_CALL).setGroup(CHANNEL).setOnlyAlertOnce(true).setVisibility(Notification.VISIBILITY_PRIVATE)
                .setShowWhen(since != 0).setUsesChronometer(since != 0);
        if (since != 0) notice.setWhen(since);
        if (Build.VERSION.SDK_INT >= 31) {
            notice.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE);
            android.graphics.Bitmap face = CallActivity.current == null ? null : CallActivity.current.picture;
            Person person = new Person.Builder().setName(name).setImportant(true).setIcon(face == null ? null : Icon.createWithBitmap(face)).build();
            notice.setStyle(Notification.CallStyle.forOngoingCall(person, end));
        } else notice.addAction(new Notification.Action.Builder(
                Icon.createWithResource(context, android.R.drawable.ic_menu_close_clear_cancel), "End call", end).build());
        return notice.build();
    }
}
