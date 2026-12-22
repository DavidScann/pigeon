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
import java.util.HashSet;
import java.util.Set;
import java.util.List;
import org.messengpui.nativeapp.NotificationPlanner.Notice;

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
    private static final ActiveNotices RECENT = new ActiveNotices();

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
        manager.notify(CALL_ID, incomingCall(context,call,title,peer,left,official(context) != null));
    }

    static Notification incomingCall(Context context, CallPlanner.Ring call, String title, String peer,
            long left, boolean installed) {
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
        return built;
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
        Notification notice = missedCall(context, call, title);
        // Bound older missed calls separately so a new ring still has room.
        String tag = call.thread == null ? "call" : "call:" + call.thread;
        try {
            java.util.List<StatusBarNotification> older = new java.util.ArrayList<>();
            for (StatusBarNotification n : manager.getActiveNotifications()) {
                if (n.getId() == MISSED_ID && !tag.equals(n.getTag())) older.add(n);
            }
            older.sort(java.util.Comparator.comparingLong(StatusBarNotification::getPostTime));
            for (int i=0; i<=older.size()-ActiveNotices.MISSED; ++i)
                manager.cancel(older.get(i).getTag(), MISSED_ID);
        } catch (RuntimeException unavailable) { /* The newest call can still be shown. */ }
        manager.notify(tag, MISSED_ID, notice);
    }

    static Notification missedCall(Context context, CallPlanner.Missed call, String title) {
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
        return notice.build();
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

    /** Called once per new account or service start. Untracked private alerts
     * cannot be safely reconstructed after process death. Retire those without
     * persisting senders, bodies or extra message IDs in preferences. */
    static void bind(Context context, String account) {
        synchronized (RECENT) {
            RECENT.switchOwner(account);
            NotificationManager manager = context.getSystemService(NotificationManager.class);
            if (manager == null) return;
            Set<String> current = posted(manager);
            if (current == null) return;
            for (String thread : current) if (!RECENT.tracks(thread)) manager.cancel(TAG_PREFIX+thread, THREAD_ID);
            RECENT.snapshot(current);
        }
    }

    static ActiveNotices.Snapshot snapshot(Context context) {
        synchronized (RECENT) {
            if (RECENT.empty()) return null;
            NotificationManager manager = context.getSystemService(NotificationManager.class);
            if (manager == null) return null;
            Set<String> current = posted(manager);
            return current == null ? null : RECENT.snapshot(current);
        }
    }

    /** An edit replaces an existing notification quietly. A withdrawal or
     * read of its last line removes just that message notification. */
    static void refresh(Context context, String account, ChatAlerts alerts, ActiveNotices.Snapshot snapshot,
            List<Notice> refreshed) {
        boolean previews = alerts.previews();
        List<ActiveNotices.Update> changes = snapshot.reconcile(previews ? refreshed : ActiveNotices.privateLines(refreshed));
        if (changes.isEmpty()) return;
        java.util.Set<String> silenced = new java.util.HashSet<>();
        for (ActiveNotices.Update change : changes)
            if (alerts.accountMuted(change.thread)) silenced.add(change.thread);
        synchronized (RECENT) {
            NotificationManager manager = context.getSystemService(NotificationManager.class);
            if (manager == null || MessengerSyncState.signingOut || !RECENT.belongsTo(account) || previews != alerts.previews()) return;
            Set<String> current = posted(manager);
            if (current == null) return;
            for (ActiveNotices.Update change : changes) {
                String thread = change.thread;
                if (!current.contains(thread)) { RECENT.remove(thread); continue; }
                if (!RECENT.apply(change)) continue;
                if (change.next.isEmpty() || thread.equals(MessengerSyncState.openThread) || alerts.muted(thread)
                        || silenced.contains(thread)) {
                    RECENT.remove(thread);
                    manager.cancel(TAG_PREFIX+thread, THREAD_ID);
                } else publish(context, manager, change.next, true, previews);
            }
        }
    }

    /** A system swipe can arrive after a quiet update already went out. */
    static void dismissed(Context context, String token) {
        synchronized (RECENT) {
            String thread = RECENT.dismiss(token);
            if (thread == null) return;
            NotificationManager manager = context.getSystemService(NotificationManager.class);
            if (manager != null) manager.cancel(TAG_PREFIX + thread, THREAD_ID);
        }
    }

    /** A dismissed notification starts its conversation over. */
    static void post(Context context, String account, ChatAlerts alerts, List<Notice> conversation) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager == null || conversation.isEmpty()) return;
        String thread = conversation.get(0).threadId;
        if (alerts.accountMuted(thread)) return;
        synchronized (RECENT) {
            if (MessengerSyncState.signingOut || !RECENT.belongsTo(account) || thread.equals(MessengerSyncState.openThread)
                    || alerts.muted(thread)) return;
            String oldest = RECENT.oldestToEvict(thread);
            if (oldest != null) manager.cancel(TAG_PREFIX+oldest, THREAD_ID);
            Set<String> current = RECENT.tracks(thread) ? posted(manager) : null;
            boolean previews = alerts.previews();
            List<Notice> lines = RECENT.append(thread,previews ? conversation : ActiveNotices.privateLines(conversation),
                    current!=null && current.contains(thread));
            if (!lines.isEmpty()) publish(context,manager,lines,false,previews);
        }
    }

    @SuppressWarnings("deprecation")
    private static void publish(Context context, NotificationManager manager, List<Notice> lines, boolean quiet, boolean previews) {
        Notice notice = lines.get(lines.size()-1);
        String token = RECENT.token(notice.threadId);
        if (token == null) return;
        manager.notify(TAG_PREFIX + notice.threadId, THREAD_ID, message(context, lines, quiet, previews, token));
    }

    @SuppressWarnings("deprecation")
    static Notification message(Context context, List<Notice> lines, boolean quiet, boolean previews, String token) {
        Notice notice = lines.get(lines.size()-1);
        Intent dismiss = new Intent(context, MessageDismissReceiver.class)
                .setData(Uri.fromParts("messengpui", "dismiss-message/" + token, null))
                .putExtra(MessageDismissReceiver.TOKEN, token);
        PendingIntent dismissPending = PendingIntent.getBroadcast(context, 7, dismiss,
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_ONE_SHOT);
        Intent open = new Intent(context, WebSessionStatusActivity.class)
                .setData(Uri.fromParts("messengpui", "thread/" + notice.threadId, null))
                .putExtra(WebSessionStatusActivity.EXTRA_THREAD, notice.threadId)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        PendingIntent tap = PendingIntent.getActivity(context, 2, open, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        // The lock screen shows no names or text; the full notification needs an unlocked phone.
        Notification hidden = new Notification.Builder(context, CHANNEL_MESSAGES)
                .setSmallIcon(android.R.drawable.stat_notify_chat).setContentTitle("Messenger").setContentText("New message").build();
        Notification.Builder builder = new Notification.Builder(context, CHANNEL_MESSAGES)
                .setSmallIcon(android.R.drawable.stat_notify_chat)
                .setOnlyAlertOnce(quiet)
                .setCategory(Notification.CATEGORY_MESSAGE)
                .setGroup(GROUP)
                .setWhen(notice.timestampMs)
                .setShowWhen(true)
                .setAutoCancel(true)
                .setVisibility(Notification.VISIBILITY_PRIVATE)
                .setPublicVersion(hidden)
                .setDeleteIntent(dismissPending)
                .setContentIntent(tap);
        if (previews) {
            String title = firstNonBlank(notice.title, notice.senderName, "Messenger");
            String latest = NotificationPlanner.preview(notice.body);
            String sender = firstNonBlank(notice.senderName,notice.title,"Someone");
            Notification.MessagingStyle style = new Notification.MessagingStyle("You").setConversationTitle(title);
            for (Notice line : lines) style.addMessage(NotificationPlanner.preview(line.body), line.timestampMs,
                    firstNonBlank(line.senderName,line.title,"Someone"));
            builder.setContentTitle(title)
                    .setContentText(sender.equals(title) ? latest : sender + ": " + latest).setStyle(style);
        } else builder.setContentTitle("Messenger").setContentText("New message");
        return builder.build();
    }

    private static Set<String> posted(NotificationManager manager) {
        Set<String> result = new HashSet<>();
        try {
            for (StatusBarNotification n : manager.getActiveNotifications()) {
                String tag = n.getTag();
                if (n.getId()==THREAD_ID && tag!=null && tag.startsWith(TAG_PREFIX))
                    result.add(tag.substring(TAG_PREFIX.length()));
            }
            return result;
        } catch (RuntimeException unavailable) { return null; }
    }

    /** Hide previously visible text immediately when the preference is disabled.
     * Future messages still notify, including for these same threads. */
    static void hidePreviews(Context context) {
        synchronized (RECENT) {
            NotificationManager manager = context.getSystemService(NotificationManager.class);
            if (manager == null) return;
            Set<String> active = RECENT.threads();
            Set<String> posted = posted(manager);
            if (posted != null) active.addAll(posted);
            for (String thread : active) cancelMessages(context, thread);
        }
    }

    static void cancelMessages(Context context, String thread) {
        synchronized (RECENT) {
            RECENT.remove(thread);
            NotificationManager manager = context.getSystemService(NotificationManager.class);
            if (manager != null) manager.cancel(TAG_PREFIX+thread, THREAD_ID);
        }
    }

    /** Opening a conversation clears its notification. */
    static void cancelThread(Context context, String threadId) {
        if (threadId == null) return;
        cancelMessages(context,threadId);
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager != null) manager.cancel("call:" + threadId, MISSED_ID);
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
