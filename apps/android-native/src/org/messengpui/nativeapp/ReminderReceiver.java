package org.messengpui.nativeapp;

import android.app.AlarmManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.net.Uri;
import android.service.notification.StatusBarNotification;
import java.io.File;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;

/** One inexact Android alarm for all private message reminders. The alarm itself has no extras. */
public final class ReminderReceiver extends BroadcastReceiver {
    private static final String CHANNEL = "message-reminders";
    private static final int NOTICE = 6;
    private static final ExecutorService WORKER = Executors.newSingleThreadExecutor();

    private static SharedPreferences store(Context app) {
        return app.getSharedPreferences(CHANNEL, Context.MODE_PRIVATE);
    }

    static boolean allowed(Context app) {
        NotificationManager manager = app.getSystemService(NotificationManager.class);
        if (manager == null || !manager.areNotificationsEnabled()) return false;
        NotificationChannel channel = manager.getNotificationChannel(CHANNEL);
        return channel == null || channel.getImportance() != NotificationManager.IMPORTANCE_NONE;
    }

    static long saved(Context app, Reminder item) {
        return store(app).getLong(item.key(), 0);
    }

    /** Zero deletes this message's reminder. An edit replaces the existing time. */
    static void change(Context app, Reminder item, Consumer<Boolean> finished) {
        WORKER.execute(() -> {
            boolean ok = false;
            try {
                MessengerSyncState.Snapshot session = MessengerSyncState.get();
                if (item.account.equals(session.account) && !session.rejected() && !MessengerSyncState.signingOut
                        && (item.at == 0 || allowed(app) && present(app, item))) {
                    ok = save(app, item);
                }
            } catch (RuntimeException | LinkageError unavailable) { /* The caller shows the failure. */ }
            finished.accept(ok);
        });
    }

    private static synchronized boolean save(Context app, Reminder item) {
        MessengerSyncState.Snapshot current = MessengerSyncState.get();
        if (MessengerSyncState.signingOut || !item.account.equals(current.account) || current.rejected()
                || item.at != 0 && item.at <= System.currentTimeMillis()) return false;
        SharedPreferences saved = store(app);
        String key = item.key();
        long old = saved.getLong(key, 0);
        if (item.at != 0 && old == 0 && saved.getAll().size() >= 100) return false;
        if (write(saved, key, item.at) && schedule(app)) return true;
        write(saved, key, old);
        schedule(app);
        return false;
    }

    private static boolean write(SharedPreferences saved, String key, long at) {
        return (at == 0 ? saved.edit().remove(key) : saved.edit().putLong(key, at)).commit();
    }

    private static boolean schedule(Context app) {
        try {
            AlarmManager manager = app.getSystemService(AlarmManager.class);
            if (manager == null) return false;
            long next = Reminder.next(store(app).getAll());
            Intent wake = new Intent(app, ReminderReceiver.class);
            PendingIntent alarm = PendingIntent.getBroadcast(app, NOTICE, wake, PendingIntent.FLAG_IMMUTABLE);
            if (next == 0) manager.cancel(alarm);
            else manager.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, next, alarm);
            return true;
        } catch (RuntimeException unavailable) { return false; }
    }

    /** Re-install the alarm after reboot or an app update. No session is started. */
    static synchronized void restore(Context app) {
        try { if (!store(app).getAll().isEmpty()) schedule(app); }
        catch (RuntimeException unavailable) { /* Do not interrupt sync startup. */ }
    }

    /** Called by the sign-out worker, serialized with edits and delivery. */
    static synchronized void clear(Context app, String account) {
        try {
            SharedPreferences.Editor left = store(app).edit();
            for (Map.Entry<String, ?> entry : store(app).getAll().entrySet()) {
                Reminder item = Reminder.read(entry.getKey(), entry.getValue());
                if (item == null || account == null || account.equals(item.account)) left.remove(entry.getKey());
            }
            left.commit();
            schedule(app);
            NotificationManager manager = app.getSystemService(NotificationManager.class);
            if (manager == null) return;
            for (StatusBarNotification saved : manager.getActiveNotifications()) {
                if (saved.getId() == NOTICE) manager.cancel(saved.getTag(), NOTICE);
            }
        } catch (RuntimeException unavailable) { /* Notices have no chat content. */ }
    }

    @Override public void onReceive(Context context, Intent intent) {
        Context app = context.getApplicationContext();
        PendingResult pending = goAsync();
        WORKER.execute(() -> {
            try { deliver(app); }
            catch (RuntimeException | LinkageError unavailable) { /* No private details in logs. */ }
            finally { pending.finish(); }
        });
    }

    static boolean present(Context app, Reminder item) {
        File db = new File(app.getNoBackupFilesDir(), "web-inbox-" + item.account + ".sqlite");
        try {
            NativeInbox.Page page = NativeInbox.readFromMessage(db.getPath(), item.account, item.thread, item.message, 1)
                    .get(2, TimeUnit.SECONDS);
            return page.isSuccess() && page.messages.size() == 1 && item.matches(page.messages.get(0));
        } catch (Exception unavailable) { return false; }
    }

    private static void deliver(Context app) {
        SharedPreferences saved = store(app);
        long now = System.currentTimeMillis();
        // Return promptly even when storage is busy and many reminders came due while asleep.
        long until = android.os.SystemClock.elapsedRealtime() + 5_000;
        try {
            for (Map.Entry<String, ?> entry : saved.getAll().entrySet()) {
                if (android.os.SystemClock.elapsedRealtime() >= until) break;
                Reminder item = Reminder.read(entry.getKey(), entry.getValue());
                if (item == null || item.at > now) continue;
                boolean show = false;
                try (NativeSessionStore.Candidate owner = NativeSessionStore.forWebSession(app, item.account).readCandidate(item.account)) {
                    show = owner != null && allowed(app) && present(app, item);
                } catch (NativeSessionStore.StoreException unavailable) { /* Fail closed. */ }
                synchronized (ReminderReceiver.class) {
                    if (saved.getLong(item.key(), 0) != item.at || !write(saved, item.key(), 0)) continue;
                    MessengerSyncState.Snapshot current = MessengerSyncState.get();
                    // Also of an account that is not open: a tap opens it.
                    if (show && !MessengerSyncState.signingOut
                            && (!current.rejected() || !item.account.equals(current.account))) post(app, item);
                }
            }
        } finally { restore(app); }
    }

    static Notification notification(Context app, Reminder item, String token) {
        Intent open = new Intent(app, WebSessionStatusActivity.class)
                .setData(Uri.fromParts("messengpui", "reminder/" + token, null))
                .putExtra(WebSessionStatusActivity.EXTRA_ACCOUNT, item.account)
                .putExtra(WebSessionStatusActivity.EXTRA_THREAD, item.thread)
                .putExtra(WebSessionStatusActivity.EXTRA_REMINDER, item.message)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        PendingIntent tap = PendingIntent.getActivity(app, NOTICE, open,
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_ONE_SHOT);
        return new Notification.Builder(app, CHANNEL)
                .setSmallIcon(android.R.drawable.ic_lock_idle_alarm)
                .setCategory(Notification.CATEGORY_REMINDER).setVisibility(Notification.VISIBILITY_SECRET)
                .setContentTitle("Reminder from you").setContentText("Open message")
                .setShowWhen(true).setWhen(item.at).setAutoCancel(true).setContentIntent(tap).build();
    }

    private static void post(Context app, Reminder item) {
        NotificationManager manager = app.getSystemService(NotificationManager.class);
        if (manager == null) return;
        String token = UUID.randomUUID().toString();
        manager.createNotificationChannel(new NotificationChannel(CHANNEL, "Reminders", NotificationManager.IMPORTANCE_DEFAULT));
        manager.notify(token, NOTICE, notification(app, item, token));
    }
}
