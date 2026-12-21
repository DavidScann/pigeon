package org.messengpui.nativeapp;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.graphics.drawable.Icon;
import android.net.Uri;
import android.service.notification.StatusBarNotification;
import java.util.ArrayDeque;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Builds and posts the notifications: the quiet ongoing one for the sync service and one per
 * conversation for messages. Message text goes straight into the notification and is kept only as
 * the last few lines of each open conversation, in memory.
 */
final class MessageNotifier {
    static final String CHANNEL_SYNC = "sync", CHANNEL_MESSAGES = "messages";
    static final int SYNC_ID = 1;
    /** A new id: a channel's sound and importance cannot change once created. The old "calls" channel is removed. */
    static final String CHANNEL_RINGING = "ringing", CHANNEL_MISSED = "missed-calls";
    static final int CALL_ID = 3, MISSED_ID = 4;
    private static final int THREAD_ID = 2;
    private static final String TAG_PREFIX = "thread:", GROUP = "org.messengpui.nativeapp.MESSAGES";
    private static final int STYLE_LINES = 6;

    private static final class Line {
        final String text, sender;
        final long at;
        Line(String text, String sender, long at) { this.text = text; this.sender = sender; this.at = at; }
    }

    private static final Map<String, ArrayDeque<Line>> RECENT =
            new LinkedHashMap<String, ArrayDeque<Line>>(16, 0.75f, true) {
                private static final long serialVersionUID = 1L;
                @Override protected boolean removeEldestEntry(Map.Entry<String, ArrayDeque<Line>> oldest) {
                    return size() > 48;
                }
            };

    private MessageNotifier() {}

    static void ensureChannels(Context context) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager == null) return;
        NotificationChannel sync = new NotificationChannel(CHANNEL_SYNC, "Connection", NotificationManager.IMPORTANCE_LOW);
        sync.setDescription("Shown while Messenger stays connected to receive messages");
        sync.setShowBadge(false);
        NotificationChannel messages = new NotificationChannel(CHANNEL_MESSAGES, "Messages", NotificationManager.IMPORTANCE_HIGH);
        messages.setDescription("New messages");
        manager.createNotificationChannel(sync);
        manager.createNotificationChannel(messages);
        manager.deleteNotificationChannel("calls");
        NotificationChannel ringing = new NotificationChannel(CHANNEL_RINGING, "Incoming calls", NotificationManager.IMPORTANCE_HIGH);
        ringing.setDescription("Rings while someone is calling you in Meta’s Messenger");
        ringing.setSound(android.provider.Settings.System.DEFAULT_RINGTONE_URI, new android.media.AudioAttributes.Builder()
                .setUsage(android.media.AudioAttributes.USAGE_NOTIFICATION_RINGTONE)
                .setContentType(android.media.AudioAttributes.CONTENT_TYPE_SONIFICATION).build());
        ringing.enableVibration(true);
        ringing.setVibrationPattern(new long[]{0, 700, 500, 700, 500, 700});
        ringing.setLockscreenVisibility(Notification.VISIBILITY_PRIVATE);
        ringing.setShowBadge(false);
        manager.createNotificationChannel(ringing);
        NotificationChannel missed = new NotificationChannel(CHANNEL_MISSED, "Missed calls", NotificationManager.IMPORTANCE_LOW);
        missed.setDescription("A quiet note when a call ended before you opened Messenger");
        manager.createNotificationChannel(missed);
    }

    static Intent official(Context context) {
        return context.getPackageManager().getLaunchIntentForPackage("com.facebook.orca");
    }

    /**
     * Rings: one high-importance notification with a looping ringtone-style sound, which stays until
     * {@link #cancelCall} or its own timeout. {@code title} is the conversation, when the caller maps to
     * one; the lock screen shows neither it nor the caller. A refresh with the title does not ring again.
     */
    static void ring(Context context, CallPlanner.Ring call, String title, String peer) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager == null) return;
        long left = call.until - System.currentTimeMillis();
        if (left <= 0) { manager.cancel(CALL_ID); return; }
        if (!allowed(context)) return;
        boolean installed = official(context) != null;
        String kind = call.video ? "Incoming Messenger video call" : "Incoming Messenger call";
        Intent open = new Intent(context, CallOpenActivity.class)
                .putExtra(CallOpenActivity.EXTRA_TOKEN, call.token).putExtra(CallOpenActivity.EXTRA_PEER, peer)
                .setData(Uri.fromParts("messengpui", "call/" + call.token, null))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_NO_HISTORY);
        PendingIntent openPending = PendingIntent.getActivity(context, 3, open, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        PendingIntent dismissPending = PendingIntent.getService(context, 4,
                new Intent(context, MessengerSyncService.class).setAction(MessengerSyncService.ACTION_DISMISS_CALL)
                        .setData(Uri.fromParts("messengpui", "dismiss/" + call.token, null))
                        .putExtra(CallOpenActivity.EXTRA_TOKEN, call.token),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        Notification hidden = new Notification.Builder(context, CHANNEL_RINGING)
                .setSmallIcon(android.R.drawable.sym_call_incoming).setContentTitle(kind).build();
        Notification.Builder notice = new Notification.Builder(context, CHANNEL_RINGING)
                .setSmallIcon(android.R.drawable.sym_call_incoming)
                .setCategory(Notification.CATEGORY_CALL).setVisibility(Notification.VISIBILITY_PRIVATE)
                .setPublicVersion(hidden)
                .setContentTitle(title == null || title.trim().isEmpty() ? kind : title.trim())
                .setContentText(installed ? (title == null || title.trim().isEmpty() ? "Open Meta’s Messenger to answer"
                        : kind + " · answer in Meta’s Messenger") : "Answer on another device")
                .setTimeoutAfter(Math.min(45000, left)).setAutoCancel(true).setOnlyAlertOnce(true)
                .setDeleteIntent(dismissPending);
        if (installed) notice.setContentIntent(openPending);
        if (installed) notice.addAction(new Notification.Action.Builder(
                Icon.createWithResource(context, android.R.drawable.sym_action_call), "Open Messenger", openPending).build());
        notice.addAction(new Notification.Action.Builder(
                Icon.createWithResource(context, android.R.drawable.ic_menu_close_clear_cancel), "Dismiss", dismissPending).build());
        Notification built = notice.build();
        built.flags |= Notification.FLAG_INSISTENT;
        manager.notify(CALL_ID, built);
    }

    /** Stops the ringing: the call ended, timed out, was handled, or the service is going away. */
    static void cancelCall(Context context) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager != null) manager.cancel(CALL_ID);
    }

    /**
     * A quiet note that a call ended with nobody opening Messenger. It never makes a sound, and the lock
     * screen shows only "Missed call". Tapping it opens the conversation here, when it is known.
     */
    static void missed(Context context, CallPlanner.Missed call, String title) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager == null || !allowed(context)) return;
        String kind = call.video ? "Missed video call" : "Missed call";
        Notification hidden = new Notification.Builder(context, CHANNEL_MISSED)
                .setSmallIcon(android.R.drawable.sym_call_missed).setContentTitle(kind).build();
        Notification.Builder notice = new Notification.Builder(context, CHANNEL_MISSED)
                .setSmallIcon(android.R.drawable.sym_call_missed)
                .setCategory(Notification.CATEGORY_MISSED_CALL).setVisibility(Notification.VISIBILITY_PRIVATE)
                .setPublicVersion(hidden)
                .setContentTitle(title == null || title.trim().isEmpty() ? kind : title.trim())
                .setContentText(title == null || title.trim().isEmpty() ? "Open chats" : kind)
                .setShowWhen(true).setWhen(System.currentTimeMillis()).setAutoCancel(true);
        if (call.thread != null) {
            Intent open = new Intent(context, WebSessionStatusActivity.class)
                    .setData(Uri.fromParts("messengpui", "thread/" + call.thread, null))
                    .putExtra(WebSessionStatusActivity.EXTRA_THREAD, call.thread)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
            notice.setContentIntent(PendingIntent.getActivity(context, 5, open, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
        } else {
            Intent open = new Intent(context, WebSessionStatusActivity.class)
                    .putExtra(WebSessionStatusActivity.EXTRA_CHATS, true)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
            notice.setContentIntent(PendingIntent.getActivity(context, 6, open, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
        }
        // One per conversation, so a second miss replaces the first rather than stacking.
        manager.notify(call.thread == null ? "call" : "call:" + call.thread, MISSED_ID, notice.build());
    }

    /** Sign-out: no missed-call note outlives the account. */
    static void cancelMissed(Context context) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager == null) return;
        try {
            for (StatusBarNotification posted : manager.getActiveNotifications())
                if (posted.getId() == MISSED_ID) manager.cancel(posted.getTag(), MISSED_ID);
        } catch (RuntimeException ignored) { }
    }

    /** True unless the person has switched this app's notifications off (or has not allowed them yet). */
    static boolean allowed(Context context) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        return manager != null && manager.areNotificationsEnabled();
    }

    /** The content-free ongoing notification, with a Disconnect action. */
    @SuppressWarnings("deprecation")
    static Notification sync(Context context, String text) {
        PendingIntent open = PendingIntent.getActivity(context, 0,
                new Intent(context, WebSessionStatusActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        PendingIntent disconnect = PendingIntent.getService(context, 1,
                new Intent(context, MessengerSyncService.class).setAction(MessengerSyncService.ACTION_DISCONNECT),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        return new Notification.Builder(context, CHANNEL_SYNC)
                .setSmallIcon(android.R.drawable.stat_notify_sync_noanim)
                .setContentTitle("Messenger")
                .setContentText(text)
                .setOngoing(true)
                .setShowWhen(false)
                .setCategory(Notification.CATEGORY_SERVICE)
                .setVisibility(Notification.VISIBILITY_SECRET)
                .setContentIntent(open)
                .addAction(new Notification.Action.Builder(
                        Icon.createWithResource(context, android.R.drawable.ic_menu_close_clear_cancel), "Disconnect", disconnect).build())
                .build();
    }

    static void updateSync(Context context, String text) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager != null) manager.notify(SYNC_ID, sync(context, text));
    }

    /** Posts or updates the conversation's notification with its last few messages. */
    @SuppressWarnings("deprecation")
    static void post(Context context, List<NotificationPlanner.Notice> conversation) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager == null) return;
        NotificationPlanner.Notice notice = conversation.get(conversation.size() - 1);
        String tag = TAG_PREFIX + notice.threadId;
        String title = firstNonBlank(notice.title, notice.senderName, "Messenger");
        Line latest;
        Notification.MessagingStyle style;
        synchronized (RECENT) {
            // A dismissed notification starts its conversation over; an updated one keeps its earlier lines.
            ArrayDeque<Line> lines = RECENT.get(tag);
            if (lines == null || !active(manager, tag)) {
                lines = new ArrayDeque<>();
                RECENT.put(tag, lines);
            }
            for (NotificationPlanner.Notice item : conversation) {
                String sender = firstNonBlank(item.senderName, item.title, "Someone");
                lines.addLast(new Line(NotificationPlanner.preview(item.body), sender, item.timestampMs));
            }
            while (lines.size() > STYLE_LINES) lines.removeFirst();
            latest = lines.getLast();
            style = new Notification.MessagingStyle("You").setConversationTitle(title);
            for (Line line : lines) style.addMessage(line.text, line.at, line.sender);
        }
        Intent open = new Intent(context, WebSessionStatusActivity.class)
                .setData(Uri.fromParts("messengpui", "thread/" + notice.threadId, null))
                .putExtra(WebSessionStatusActivity.EXTRA_THREAD, notice.threadId)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        PendingIntent tap = PendingIntent.getActivity(context, 2, open, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        // The lock screen shows no names or text; the full notification needs an unlocked phone.
        Notification hidden = new Notification.Builder(context, CHANNEL_MESSAGES)
                .setSmallIcon(android.R.drawable.stat_notify_chat).setContentTitle("Messenger").setContentText("New message").build();
        Notification built = new Notification.Builder(context, CHANNEL_MESSAGES)
                .setSmallIcon(android.R.drawable.stat_notify_chat)
                .setContentTitle(title)
                .setContentText(latest.sender.equals(title) ? latest.text : latest.sender + ": " + latest.text)
                .setStyle(style)
                .setCategory(Notification.CATEGORY_MESSAGE)
                .setGroup(GROUP)
                .setWhen(notice.timestampMs)
                .setShowWhen(true)
                .setAutoCancel(true)
                .setVisibility(Notification.VISIBILITY_PRIVATE)
                .setPublicVersion(hidden)
                .setContentIntent(tap)
                .build();
        manager.notify(tag, THREAD_ID, built);
    }

    private static boolean active(NotificationManager manager, String tag) {
        try {
            for (StatusBarNotification posted : manager.getActiveNotifications())
                if (posted.getId() == THREAD_ID && tag.equals(posted.getTag())) return true;
        } catch (RuntimeException e) {
            // Without the list, keep the lines; the next notification replaces this one anyway.
            return true;
        }
        return false;
    }

    /** Opening a conversation clears its notification. */
    static void cancelThread(Context context, String threadId) {
        if (threadId == null) return;
        String tag = TAG_PREFIX + threadId;
        synchronized (RECENT) { RECENT.remove(tag); }
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager != null) {
            manager.cancel(tag, THREAD_ID);
            manager.cancel("call:" + threadId, MISSED_ID);
        }
    }

    /** Sign-out: no conversation notification outlives the account. */
    static void cancelAllMessages(Context context) {
        cancelCall(context);
        cancelMissed(context);
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        synchronized (RECENT) { RECENT.clear(); }
        if (manager == null) return;
        try {
            for (StatusBarNotification posted : manager.getActiveNotifications())
                if (posted.getId() == THREAD_ID && posted.getTag() != null && posted.getTag().startsWith(TAG_PREFIX))
                    manager.cancel(posted.getTag(), THREAD_ID);
        } catch (RuntimeException ignored) { }
    }

    private static String firstNonBlank(String... options) {
        for (String option : options) if (option != null && !option.trim().isEmpty()) return option.trim();
        return "";
    }
}
