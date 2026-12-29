package org.messengpui.nativeapp;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Person;
import android.app.RemoteInput;
import android.content.Context;
import android.content.Intent;
import android.graphics.drawable.Icon;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.service.notification.StatusBarNotification;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import org.messengpui.nativeapp.NotificationPlanner.Notice;

/**
 * Builds and posts the notifications: the quiet ongoing one for the sync service and, for messages,
 * one per conversation under a silent group summary. Message text goes straight into the notification
 * and is kept only as the last few lines of each open conversation, in memory.
 */
final class MessageNotifier {
    static final String CHANNEL_SYNC = "sync", CHANNEL_MESSAGES = "messages";
    static final int SYNC_ID = 1;
    /** A new id: a channel's sound and importance cannot change once created. The old "calls" channel is removed. */
    static final String CHANNEL_RINGING = "ringing", CHANNEL_WAITING = "call-waiting", CHANNEL_MISSED = "missed-calls";
    static final int CALL_ID = 3, MISSED_ID = 4;
    private static final int THREAD_ID = 2, SUMMARY_ID = 5;
    private static final String TAG_PREFIX = "thread:", GROUP = "org.messengpui.nativeapp.MESSAGES";
    private static final ActiveNotices RECENT = new ActiveNotices();
    /** Extras of a notification that carries a reply's progress, so it outlives the process. */
    private static final String REPLY_ACCOUNT = "reply_account", REPLY_STATE = "reply_state",
            REPLY_TEXT = "reply_text", REPLY_TITLE = "reply_title";
    /** Set on a reply notice outside the group, which a cold start leaves alone. */
    private static final String REPLY_ALONE = "reply_alone";
    /** Set on a bubble's emptied notice, which is outside the group and left alone as well. */
    private static final String BUBBLE_IDLE = "bubble_idle";
    /** Chats whose notification may float as a bubble. */
    private static final Set<String> BUBBLES = new HashSet<>();
    private static boolean summaryShown;

    private MessageNotifier() {}

    static void ensureChannels(Context context) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager == null) return;
        NotificationChannel sync = new NotificationChannel(CHANNEL_SYNC, "Connection", NotificationManager.IMPORTANCE_LOW);
        sync.setDescription("Shown while Pigeon stays connected to receive messages");
        sync.setShowBadge(false);
        NotificationChannel messages = new NotificationChannel(CHANNEL_MESSAGES, "Messages", NotificationManager.IMPORTANCE_HIGH);
        messages.setDescription("New messages");
        manager.createNotificationChannel(sync);
        manager.createNotificationChannel(messages);
        manager.deleteNotificationChannel("calls");
        NotificationChannel ringing = new NotificationChannel(CHANNEL_RINGING, "Incoming calls", NotificationManager.IMPORTANCE_HIGH);
        ringing.setDescription("Rings while someone is calling you");
        ringing.setSound(android.provider.Settings.System.DEFAULT_RINGTONE_URI, new android.media.AudioAttributes.Builder()
                .setUsage(android.media.AudioAttributes.USAGE_NOTIFICATION_RINGTONE)
                .setContentType(android.media.AudioAttributes.CONTENT_TYPE_SONIFICATION).build());
        ringing.enableVibration(true);
        ringing.setVibrationPattern(new long[]{0, 700, 500, 700, 500, 700});
        ringing.setLockscreenVisibility(Notification.VISIBILITY_PRIVATE);
        ringing.setShowBadge(false);
        manager.createNotificationChannel(ringing);
        NotificationChannel waiting = new NotificationChannel(CHANNEL_WAITING, "Calls during a call", NotificationManager.IMPORTANCE_HIGH);
        waiting.setDescription("Shows who is calling while you are in a call, without ringing");
        waiting.setSound(null, null);
        waiting.enableVibration(true);
        waiting.setVibrationPattern(new long[]{0, 200});
        waiting.setLockscreenVisibility(Notification.VISIBILITY_PRIVATE);
        waiting.setShowBadge(false);
        manager.createNotificationChannel(waiting);
        NotificationChannel missed = new NotificationChannel(CHANNEL_MISSED, "Missed calls", NotificationManager.IMPORTANCE_LOW);
        missed.setDescription("A quiet note when nobody answered a call");
        manager.createNotificationChannel(missed);
    }

    static Intent official(Context context) {
        return context.getPackageManager().getLaunchIntentForPackage("com.facebook.orca");
    }

    /**
     * Rings: one high-importance notification with a looping ringtone-style sound, which stays until
     * {@link #cancelCall} or its own timeout. {@code title} is the conversation, when the caller maps to
     * one; the lock screen shows neither it nor the caller. A refresh with the title does not ring again.
     * {@code account} is given when the chat's calls can be answered here, and {@code group} says that an ordinary group
     * calls, which is the peer then.
     *
     * @return whether it only shows, as a call is under way here. Once that is over it has to ring.
     */
    static boolean ring(Context context, CallPlanner.Ring call, String title, String peer, String account, boolean group) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager == null) return false;
        long left = call.until - System.currentTimeMillis();
        if (left <= 0) { manager.cancel(CALL_ID); return false; }
        Intent own = account == null || peer == null ? null
                : group ? CallActivity.ringing(context, account, call.thread, title, call.token, call.until, call.video)
                : CallActivity.incoming(context, account, call.thread, peer, title, call.token, call.until, call.video);
        boolean busy = CallService.busy(context);
        // In the app it is seen without notifications too.
        if (own != null && !busy) CallBar.ring(own, title, call.video, call.until);
        if (!allowed(context)) return false;
        if (own != null && !busy && !group) CallRingingService.begin(context, account, peer, call.token, call.video);
        manager.notify(CALL_ID, incomingCall(context, call, title, peer, left, own, busy, official(context) != null));
        return busy;
    }

    /**
     * @param own the call screen, where the call can be answered here; else Messenger is offered
     * @param busy whether a call is under way here, which nothing may take away
     */
    static Notification incomingCall(Context context, CallPlanner.Ring call, String title, String peer,
            long left, Intent own, boolean busy, boolean installed) {
        boolean named = title != null && !title.trim().isEmpty();
        String kind = call.video ? "Incoming video call" : "Incoming audio call";
        PendingIntent openPending = null, answerPending = null;
        if (own != null && !busy) {
            openPending = PendingIntent.getActivity(context, 3, own, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
            answerPending = PendingIntent.getActivity(context, 7, new Intent(own).putExtra(CallActivity.EXTRA_ANSWER, true),
                    PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        } else if (own == null && installed) {
            Intent open = new Intent(context, CallOpenActivity.class)
                    .putExtra(CallOpenActivity.EXTRA_TOKEN, call.token).putExtra(CallOpenActivity.EXTRA_PEER, peer)
                    .setData(Uri.fromParts("messengpui", "call/" + call.token, null))
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_NO_HISTORY);
            openPending = PendingIntent.getActivity(context, 3, open, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        }
        PendingIntent dismissPending = PendingIntent.getService(context, 4,
                new Intent(context, MessengerSyncService.class).setAction(MessengerSyncService.ACTION_DISMISS_CALL)
                        .setData(Uri.fromParts("messengpui", "dismiss/" + call.token, null))
                        .putExtra(CallOpenActivity.EXTRA_TOKEN, call.token),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        PendingIntent quietPending = PendingIntent.getService(context, 8,
                new Intent(context, MessengerSyncService.class).setAction(MessengerSyncService.ACTION_DISMISS_CALL)
                        .setData(Uri.fromParts("messengpui", "quiet/" + call.token, null))
                        .putExtra(CallOpenActivity.EXTRA_TOKEN, call.token).putExtra(MessengerSyncService.EXTRA_QUIET, true),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        String channel = busy ? CHANNEL_WAITING : CHANNEL_RINGING;
        Notification hidden = new Notification.Builder(context, channel)
                .setSmallIcon(android.R.drawable.sym_call_incoming).setContentTitle(kind).build();
        String says = own != null && busy ? "End this call to answer" : own != null ? named ? kind : "Someone is calling you"
                : installed ? named ? kind + " · answer in Meta’s Messenger" : "Open Meta’s Messenger to answer" : "Answer on another device";
        Notification.Builder notice = new Notification.Builder(context, channel)
                .setSmallIcon(android.R.drawable.sym_call_incoming)
                .setCategory(Notification.CATEGORY_CALL).setVisibility(Notification.VISIBILITY_PRIVATE)
                .setPublicVersion(hidden)
                .setContentTitle(named ? title.trim() : kind).setContentText(says)
                // Beside the connection's quiet note Android would fold them together and show no banner.
                .setGroup("ringing").setTimeoutAfter(Math.min(60_000, left)).setAutoCancel(true).setOnlyAlertOnce(true)
                .setDeleteIntent(quietPending);
        if (openPending != null) notice.setContentIntent(openPending);
        // Over the lock screen, the call screen itself comes up.
        if (answerPending != null) notice.setFullScreenIntent(openPending, true);
        boolean styled = answerPending != null && android.os.Build.VERSION.SDK_INT >= 31;
        if (styled) {
            AvatarDisk.Entry face = !named ? null : new AvatarDisk(context.getCacheDir(), String.valueOf(own.getStringExtra(CallActivity.EXTRA_ACCOUNT)))
                    .last(String.valueOf(own.getStringExtra(CallActivity.EXTRA_THREAD)));
            notice.setStyle(Notification.CallStyle.forIncomingCall(new android.app.Person.Builder().setName(named ? title.trim() : kind)
                    .setImportant(true).setIcon(face == null ? null : Icon.createWithData(face.jpeg, 0, face.jpeg.length)).build(), dismissPending, answerPending));
        } else if (answerPending != null) notice.addAction(new Notification.Action.Builder(
                Icon.createWithResource(context, android.R.drawable.sym_action_call), "Answer", answerPending).build());
        else if (openPending != null) notice.addAction(new Notification.Action.Builder(
                Icon.createWithResource(context, android.R.drawable.sym_action_call), "Open Messenger", openPending).build());
        // The caller can only be told no by the page that answers too.
        if (!styled) notice.addAction(new Notification.Action.Builder(Icon.createWithResource(context, android.R.drawable.ic_menu_close_clear_cancel),
                answerPending == null ? "Ignore" : "Decline", answerPending == null ? quietPending : dismissPending).build());
        Notification built = notice.build();
        // It would ring over the call that is under way.
        if (!busy) built.flags |= Notification.FLAG_INSISTENT;
        return built;
    }

    /** Stops the ringing: the call ended, timed out, was handled, or the service is going away. */
    static void cancelCall(Context context) {
        CallBar.quiet();
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager != null) manager.cancel(CALL_ID);
        CallRingingService.end(context);
    }

    /**
     * A quiet note that a call ended with nobody answering. It never makes a sound, and the lock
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
                .setContentTitle("Pigeon")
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
     * persisting senders, bodies or extra message IDs in preferences. A reply
     * that the process died while sending is reported as not confirmed, in a
     * notice that holds only the reply and the chat's title. */
    static void bind(Context context, String account) {
        ReplyLedger ledger = NotificationReplies.ledger(context);
        Map<String,String> unfinished = ledger.unfinished(NotificationReplies.running());
        synchronized (RECENT) {
            RECENT.switchOwner(account);
            NotificationManager manager = context.getSystemService(NotificationManager.class);
            if (manager == null) return;
            Set<String> current = posted(manager);
            if (current == null) return;
            Set<String> kept = new HashSet<>();
            for (String thread : unfinished.values()) {
                Bundle extras = extras(manager, thread);
                if (RECENT.tracks(thread) || extras == null || !account.equals(extras.getString(REPLY_ACCOUNT))) continue;
                alone(context, manager, account, thread, new ActiveNotices.Reply(ReplyOutbox.Result.UNKNOWN,
                        extras.getString(REPLY_TEXT), extras.getString(REPLY_TITLE), System.currentTimeMillis()));
                kept.add(thread);
            }
            for (String thread : current) {
                if (RECENT.tracks(thread) || kept.contains(thread)) continue;
                Bundle extras = extras(manager, thread);
                if (extras != null && account.equals(extras.getString(REPLY_ACCOUNT))
                        && (extras.getBoolean(REPLY_ALONE) || extras.getBoolean(BUBBLE_IDLE))) continue;
                // A floating chat of this account keeps its bubble, without the old lines.
                if (floats(context, manager, account, thread)) empty(context, manager, account, thread);
                else manager.cancel(TAG_PREFIX+thread, THREAD_ID);
            }
            RECENT.snapshot(current);
            syncSummary(manager, current);
        }
        for (String token : unfinished.keySet()) ledger.done(token);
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
                boolean muted = alerts.muted(thread) || silenced.contains(thread);
                // A muted chat keeps showing only what mentions or answers the person, where asked for.
                boolean quiet = muted && !(alerts.mentionsWhenMuted(thread) && RECENT.onlyForViewer(thread));
                if (!RECENT.tracks(thread) || MessengerSyncState.open(thread) || quiet) {
                    RECENT.remove(thread);
                    // Cancelling would close a bubble the person is in, also one that was only read.
                    if (floats(context, manager, account, thread)) empty(context, manager, account, thread);
                    else manager.cancel(TAG_PREFIX+thread, THREAD_ID);
                } else publish(context, manager, thread, true, previews);
            }
            syncSummary(manager, Collections.<String>emptySet());
        }
    }

    /** Chats with a notification this process can rebuild. */
    static Set<String> tracked() {
        synchronized (RECENT) { return RECENT.threads(); }
    }

    /** Adds or takes away Reply, quietly, when a chat stops or starts being writable. */
    static void regate(Context context, String account, ChatAlerts alerts, Set<String> replyable) {
        synchronized (RECENT) {
            NotificationManager manager = context.getSystemService(NotificationManager.class);
            if (manager == null || MessengerSyncState.signingOut || !RECENT.belongsTo(account)) return;
            Set<String> current = posted(manager);
            if (current == null) return;
            for (String thread : RECENT.threads())
                if (current.contains(thread) && RECENT.offer(thread, replyable.contains(thread)))
                    publish(context, manager, thread, true, alerts.previews());
        }
    }

    static void replyUsed(String thread, String token) {
        synchronized (RECENT) { RECENT.used(thread, token); }
    }

    /** A Reply action arrived twice: post the chat again, which also ends the sending spinner. */
    static void restate(Context context, String account, String thread) {
        synchronized (RECENT) {
            NotificationManager manager = context.getSystemService(NotificationManager.class);
            if (manager != null && RECENT.belongsTo(account) && RECENT.tracks(thread))
                publish(context, manager, thread, true, new ChatAlerts(context, account).previews());
        }
    }

    /** Puts a reply's progress on its chat. A confirmed reply becomes one of the chat's lines. One that
     * failed or is unknown is shown even if the chat's notification was cleared meanwhile. After a
     * process restart there is no chat to rebuild, so the reply replaces what is still posted. */
    static void reply(Context context, String account, String thread, String token, ReplyOutbox.Result result,
            String text) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager == null) return;
        ChatAlerts alerts = new ChatAlerts(context, account);
        boolean previews = alerts.previews();
        String shownText = previews ? text : null;
        long now = System.currentTimeMillis();
        // Asked again: the reply may have failed because the chat can no longer be written to.
        boolean replyable = NotificationReplies.offered(context, account, alerts, thread);
        synchronized (RECENT) {
            if (MessengerSyncState.signingOut || RECENT.bound() && !RECENT.belongsTo(account)) return;
            Set<String> current = posted(manager);
            boolean visible = current != null && current.contains(thread);
            if (!RECENT.bound()) {
                if (!visible) return;
                Bundle extras = extras(manager, thread);
                CharSequence title = extras == null ? null : extras.getCharSequence(Notification.EXTRA_CONVERSATION_TITLE);
                alone(context, manager, account, thread, new ActiveNotices.Reply(result, shownText,
                        !previews || title == null ? null : title.toString(), now));
                syncSummary(manager, Collections.singleton(thread));
                return;
            }
            boolean tracked = RECENT.tracks(thread);
            if (result == ReplyOutbox.Result.SENT) {
                if (!tracked) return;
                RECENT.sent(thread, "reply:" + token, shownText, now);
            } else {
                // Swiped away or opened while the send was starting: nothing to report yet.
                if (!tracked && result == ReplyOutbox.Result.SENDING && !visible) return;
                String oldest = RECENT.oldestToEvict(thread);
                if (oldest != null) manager.cancel(TAG_PREFIX+oldest, THREAD_ID);
                RECENT.reply(thread, result, shownText, now);
            }
            RECENT.offer(thread, replyable);
            publish(context, manager, thread, true, previews);
        }
    }

    private static void alone(Context context, NotificationManager manager, String account, String thread,
            ActiveNotices.Reply reply) {
        boolean previews = new ChatAlerts(context, account).previews();
        NoticeContent content = NoticeContent.of(Collections.<Notice>emptyList(), reply, account, previews);
        Notification.Builder builder = builder(context, account, thread, content, true);
        Bundle extras = replyExtras(account, previews ? reply : new ActiveNotices.Reply(reply.result, null, null, reply.atMs));
        extras.putBoolean(REPLY_ALONE, true);
        manager.notify(TAG_PREFIX+thread, THREAD_ID, builder.addExtras(extras).build());
    }

    /** A system swipe can arrive after a quiet update already went out. */
    static void dismissed(Context context, String token) {
        synchronized (RECENT) {
            String thread = RECENT.dismiss(token);
            if (thread == null) return;
            NotificationManager manager = context.getSystemService(NotificationManager.class);
            if (manager == null) return;
            manager.cancel(TAG_PREFIX + thread, THREAD_ID);
            syncSummary(manager, Collections.singleton(thread));
        }
    }

    /** A dismissed notification starts its conversation over.
     *
     * @param replyable whether the chat can be written to now, see {@link NotificationReplies#offered} */
    static void post(Context context, String account, ChatAlerts alerts, List<Notice> conversation,
            boolean replyable) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager == null || conversation.isEmpty()) return;
        String thread = conversation.get(0).threadId;
        boolean onAccount = alerts.accountMuted(thread);
        boolean muted = onAccount || alerts.muted(thread);
        conversation = NotificationPlanner.audible(conversation, muted, alerts.mentionsWhenMuted(thread));
        if (conversation.isEmpty()) return;
        // Only a chat that can be written to: never a request, spam, a blocked or a left one. Reads the inbox.
        boolean bubble = bubbles(context, account, alerts, thread);
        synchronized (RECENT) {
            // Asked again under the lock: muted since, unless it was muted already and only mentions are here.
            if (MessengerSyncState.signingOut || !RECENT.belongsTo(account) || MessengerSyncState.open(thread)
                    || alerts.muted(thread) && !(muted && alerts.mentionsWhenMuted(thread))) return;
            if (bubble) BUBBLES.add(thread);
            else BUBBLES.remove(thread);
            String oldest = RECENT.oldestToEvict(thread);
            if (oldest != null) manager.cancel(TAG_PREFIX+oldest, THREAD_ID);
            boolean tracked = RECENT.tracks(thread);
            Set<String> current = tracked ? posted(manager) : null;
            // A reply notice kept across a restart carries over, so a new message does not hide it.
            Bundle kept = tracked ? null : extras(manager, thread);
            boolean previews = alerts.previews();
            // A muted chat keeps no line from before it was muted beside a mention.
            List<Notice> lines = RECENT.append(thread,previews ? conversation : ActiveNotices.privateLines(conversation),
                    current!=null && current.contains(thread) && (!muted || RECENT.onlyForViewer(thread)));
            if (lines.isEmpty()) return;
            if (kept != null && kept.getBoolean(REPLY_ALONE) && account.equals(kept.getString(REPLY_ACCOUNT)))
                RECENT.reply(thread, ReplyOutbox.Result.values()[kept.getInt(REPLY_STATE)],
                        previews ? kept.getString(REPLY_TEXT) : null, conversation.get(0).timestampMs);
            RECENT.offer(thread, replyable);
            publish(context,manager,thread,false,previews);
        }
    }

    /** Whether this chat's notification may float. Reads the inbox. */
    private static boolean bubbles(Context context, String account, ChatAlerts alerts, String thread) {
        return Build.VERSION.SDK_INT >= 30 && Bubbles.chosen(context) && alerts.previews() && !MessengerSyncState.open(thread)
                && ChatShortcuts.writable(new java.io.File(context.getNoBackupFilesDir(),
                        "web-inbox-" + account + ".sqlite").getAbsolutePath(), account, thread);
    }

    /**
     * Has the chat float at once, as asked for in the app. Its notification, which Android needs for this, says
     * nothing and makes no sound. Reads the inbox. False when the chat cannot float.
     */
    static boolean bubble(Context context, String account, String thread, String title) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (Build.VERSION.SDK_INT < 30 || manager == null || !new ChatAlerts(context, account).previews()
                || !ChatShortcuts.writable(new java.io.File(context.getNoBackupFilesDir(),
                        "web-inbox-" + account + ".sqlite").getAbsolutePath(), account, thread)
                || !ChatShortcuts.ensure(context, account, thread, title)) return false;
        synchronized (RECENT) {
            if (MessengerSyncState.signingOut || !RECENT.belongsTo(account)) return false;
            // What was new is read in the bubble.
            RECENT.remove(thread);
            BUBBLES.add(thread);
            idle(context, manager, account, thread, title, true);
            syncSummary(manager, Collections.singleton(thread));
        }
        return true;
    }

    /** Bubbles were turned off here: those that are open close, and the notifications on show stay without one. */
    static void closeBubbles(Context context, String account) {
        synchronized (RECENT) {
            BUBBLES.clear();
            NotificationManager manager = context.getSystemService(NotificationManager.class);
            Set<String> current = manager == null ? null : posted(manager);
            if (current == null) return;
            boolean previews = new ChatAlerts(context, account).previews();
            for (String thread : current) {
                if (RECENT.tracks(thread)) publish(context, manager, thread, true, previews);
                else if (floats(context, manager, account, thread)) {
                    // Taking the notice down leaves the bubble up. One that says it is no bubble closes it.
                    manager.notify(TAG_PREFIX+thread, THREAD_ID, builder(context, account, thread,
                            NoticeContent.seen(null, System.currentTimeMillis()), true)
                            .setGroup(BUBBLE_IDLE).setGroupAlertBehavior(Notification.GROUP_ALERT_SUMMARY).build());
                    manager.cancel(TAG_PREFIX+thread, THREAD_ID);
                }
            }
            syncSummary(manager, Collections.<String>emptySet());
        }
    }

    /** The numbers of the reactions shown now. */
    static long[] reactionNumbers() {
        synchronized (RECENT) { return RECENT.reactionNumbers(); }
    }

    /**
     * A reaction to one of the person's messages, added to that chat's notification without a sound.
     * Nothing for a muted chat, an open one or hidden names, whose notices say no more than that
     * something is new.
     */
    static void react(Context context, String account, ChatAlerts alerts, long seq, Notice notice,
            boolean replyable) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        String thread = notice.threadId;
        if (manager == null || !alerts.previews() || alerts.muted(thread) || alerts.accountMuted(thread)) return;
        boolean bubble = bubbles(context, account, alerts, thread);
        synchronized (RECENT) {
            if (MessengerSyncState.signingOut || !RECENT.belongsTo(account) || MessengerSyncState.open(thread)
                    || alerts.muted(thread) || !alerts.previews()) return;
            if (bubble) BUBBLES.add(thread);
            else BUBBLES.remove(thread);
            boolean tracked = RECENT.tracks(thread);
            if (tracked) {
                Set<String> current = posted(manager);
                // Swiped away: the chat starts over with the reaction alone.
                if (current == null || !current.contains(thread)) RECENT.remove(thread);
            }
            String oldest = RECENT.oldestToEvict(thread);
            if (oldest != null) manager.cancel(TAG_PREFIX+oldest, THREAD_ID);
            Bundle kept = tracked ? null : extras(manager, thread);
            RECENT.react(seq, notice);
            if (!RECENT.tracks(thread)) return;
            if (kept != null && kept.getBoolean(REPLY_ALONE) && account.equals(kept.getString(REPLY_ACCOUNT)))
                RECENT.reply(thread, ReplyOutbox.Result.values()[kept.getInt(REPLY_STATE)],
                        kept.getString(REPLY_TEXT), notice.timestampMs);
            RECENT.offer(thread, replyable);
            publish(context, manager, thread, true, true, true);
        }
    }

    /** Takes back the reactions among {@code asked} that the store no longer holds as they were. */
    static void unreact(Context context, String account, ChatAlerts alerts, long[] asked,
            Set<Long> standing) {
        synchronized (RECENT) {
            NotificationManager manager = context.getSystemService(NotificationManager.class);
            if (manager == null || MessengerSyncState.signingOut || !RECENT.belongsTo(account)) return;
            Set<String> current = posted(manager);
            if (current == null) return;
            for (String thread : RECENT.unreact(asked, standing)) {
                if (!current.contains(thread)) RECENT.remove(thread);
                else if (RECENT.tracks(thread)) publish(context, manager, thread, true, alerts.previews());
                else if (floats(context, manager, account, thread)) empty(context, manager, account, thread);
                else manager.cancel(TAG_PREFIX+thread, THREAD_ID);
            }
            syncSummary(manager, Collections.<String>emptySet());
        }
    }

    /** Holds the lock. Posts the chat as it stands. */
    private static void publish(Context context, NotificationManager manager, String thread, boolean quiet,
            boolean previews) {
        publish(context, manager, thread, quiet, previews, false);
    }

    /** Holds the lock. @param silent never sounds, also where nothing of the chat was posted yet */
    private static void publish(Context context, NotificationManager manager, String thread, boolean quiet,
            boolean previews, boolean silent) {
        List<Notice> lines = RECENT.lines(thread);
        ActiveNotices.Reply reply = RECENT.reply(thread);
        String token = RECENT.token(thread);
        if (token == null || lines.isEmpty() && reply == null) return;
        NoticeContent content = NoticeContent.of(lines, reply, RECENT.owner(), previews);
        String replyToken = previews ? RECENT.replyToken(thread) : null;
        String likeToken = previews ? RECENT.likeToken(thread) : null;
        boolean onlyReactions = RECENT.onlyReactions(thread);
        manager.notify(TAG_PREFIX + thread, THREAD_ID, message(context, RECENT.owner(), thread, content, reply,
                quiet, token, replyToken, likeToken, RECENT.newestReceived(thread), silent || onlyReactions,
                onlyReactions));
        // A quiet update of one chat leaves the summary alone, unless the group has none yet.
        if (!quiet || !summaryShown) {
            manager.notify(SUMMARY_ID, summary(context));
            summaryShown = true;
        }
    }

    /** Holds the lock. Takes the summary down with the last chat; taking it down earlier would
     * take the remaining chats with it. */
    private static void syncSummary(NotificationManager manager, Set<String> gone) {
        if (RECENT.bound()) {
            if (!RECENT.empty()) return;
        } else {
            try {
                for (StatusBarNotification n : manager.getActiveNotifications()) {
                    String tag = n.getTag();
                    if (n.getId() == THREAD_ID && tag != null && tag.startsWith(TAG_PREFIX)
                            && !gone.contains(tag.substring(TAG_PREFIX.length()))
                            && !n.getNotification().extras.getBoolean(REPLY_ALONE)
                            && !n.getNotification().extras.getBoolean(BUBBLE_IDLE)) return;
                }
            } catch (RuntimeException unavailable) { return; }
        }
        manager.cancel(SUMMARY_ID);
        summaryShown = false;
    }

    /** The group's silent parent. It never carries a name or text. */
    static Notification summary(Context context) {
        Intent open = new Intent(context, WebSessionStatusActivity.class)
                .putExtra(WebSessionStatusActivity.EXTRA_CHATS, true)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        return new Notification.Builder(context, CHANNEL_MESSAGES)
                .setSmallIcon(android.R.drawable.stat_notify_chat)
                .setContentTitle("Pigeon").setContentText("New messages")
                .setCategory(Notification.CATEGORY_MESSAGE)
                .setGroup(GROUP).setGroupSummary(true)
                .setGroupAlertBehavior(Notification.GROUP_ALERT_CHILDREN)
                .setOnlyAlertOnce(true)
                .setShowWhen(false)
                .setVisibility(Notification.VISIBILITY_PRIVATE)
                .setContentIntent(PendingIntent.getActivity(context, 9, open,
                        PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT))
                .build();
    }

    /** What every message notification shares: how it looks, what the lock screen hides and where a tap goes. */
    @SuppressWarnings("deprecation")
    private static Notification.Builder builder(Context context, String account, String thread,
            NoticeContent content, boolean quiet) {
        Intent open = new Intent(context, WebSessionStatusActivity.class)
                .setData(Uri.fromParts("messengpui", "thread/" + thread, null))
                .putExtra(WebSessionStatusActivity.EXTRA_THREAD, thread)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        PendingIntent tap = PendingIntent.getActivity(context, 2, open, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        // The lock screen shows no names or text; the full notification needs an unlocked phone.
        Notification hidden = new Notification.Builder(context, CHANNEL_MESSAGES)
                .setSmallIcon(android.R.drawable.stat_notify_chat).setContentTitle("Pigeon").setContentText("New message").build();
        Notification.Builder builder = new Notification.Builder(context, CHANNEL_MESSAGES)
                .setSmallIcon(android.R.drawable.stat_notify_chat)
                .setOnlyAlertOnce(quiet)
                .setCategory(Notification.CATEGORY_MESSAGE)
                .setWhen(content.atMs)
                .setShowWhen(true)
                .setAutoCancel(true)
                .setVisibility(Notification.VISIBILITY_PRIVATE)
                .setPublicVersion(hidden)
                .setContentIntent(tap)
                .setContentTitle(content.title)
                .setContentText(content.text);
        // Takes it down even if the process is gone by then.
        if (content.expiresMs > 0)
            builder.setTimeoutAfter(ExpiryRules.notificationMs(content.expiresMs, System.currentTimeMillis()));
        if (!content.hidden) {
            builder.setStyle(style(content));
            // Makes it a conversation on Android 11 and later, with the shortcut ChatShortcuts publishes.
            builder.setShortcutId(ShortcutSync.id(account, thread));
        }
        return builder;
    }

    /** A null sender is the person. */
    @SuppressWarnings("deprecation")
    private static Notification.MessagingStyle style(NoticeContent content) {
        if (Build.VERSION.SDK_INT < 28) {
            Notification.MessagingStyle old = new Notification.MessagingStyle("You").setConversationTitle(content.title);
            for (NoticeContent.Line line : content.lines) old.addMessage(line.text, line.atMs, line.sender);
            return old;
        }
        Notification.MessagingStyle style = new Notification.MessagingStyle(new Person.Builder().setName("You").build())
                .setConversationTitle(content.title);
        for (NoticeContent.Line line : content.lines)
            style.addMessage(new Notification.MessagingStyle.Message(line.text, line.atMs,
                    line.sender == null ? null : new Person.Builder().setName(line.sender).build()));
        return style;
    }

    /**
     * One chat's notification, grouped under the summary.
     *
     * @param reply the reply in flight or not arrived, kept in the extras as well, or null
     * @param replyToken the Reply action's one-use identity; null leaves the action out
     * @param readMessage the newest received message shown, where Mark as read stops; may be null
     */
    static Notification message(Context context, String account, String thread, NoticeContent content,
            ActiveNotices.Reply reply, boolean quiet, String token, String replyToken, String readMessage) {
        return message(context, account, thread, content, reply, quiet, token, replyToken, null, readMessage, false,
                false);
    }

    /**
     * @param likeToken the Like action's one-use identity; null leaves the action out
     * @param silent no sound or heads-up even where this posts the chat's notification anew
     * @param nothingToRead no message is shown, so there is no Mark as read
     */
    static Notification message(Context context, String account, String thread, NoticeContent content,
            ActiveNotices.Reply reply, boolean quiet, String token, String replyToken, String likeToken,
            String readMessage, boolean silent, boolean nothingToRead) {
        Intent dismiss = new Intent(context, MessageDismissReceiver.class)
                .setData(Uri.fromParts("messengpui", "dismiss-message/" + token, null))
                .putExtra(MessageDismissReceiver.TOKEN, token);
        PendingIntent dismissPending = PendingIntent.getBroadcast(context, 7, dismiss,
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_ONE_SHOT);
        Notification.Builder builder = builder(context, account, thread, content, quiet)
                .setGroup(GROUP)
                .setDeleteIntent(dismissPending);
        // The summary is silent, so leaving the alert to it silences this one.
        if (silent) builder.setGroupAlertBehavior(Notification.GROUP_ALERT_SUMMARY);
        if (reply != null) builder.addExtras(replyExtras(account, reply));
        if (replyToken != null && !content.hidden) builder.addAction(replyAction(context, account, thread, replyToken));
        // One tap sends, so with app lock on there is none: it could not ask for the lock.
        if (likeToken != null && !content.hidden && !LockGate.on(context))
            builder.addAction(likeAction(context, account, thread, likeToken, readMessage));
        if (!nothingToRead) builder.addAction(readAction(context, account, thread, readMessage));
        if (Build.VERSION.SDK_INT >= 30 && !content.hidden && BUBBLES.contains(thread))
            builder.setBubbleMetadata(Bubble.of(context, account, thread, false, false));
        return builder.build();
    }

    @SuppressWarnings("deprecation")
    private static Notification.Action replyAction(Context context, String account, String thread, String token) {
        // A typed reply cannot ask for app lock, so with the lock on, Reply opens the chat behind it.
        if (LockGate.on(context)) return openToReply(context, thread);
        Intent reply = actionIntent(context, MessageActionReceiver.REPLY, "reply/" + token, account, thread)
                .putExtra(MessageActionReceiver.TOKEN, token);
        // The system writes the typed text into the intent, so from Android 12 it has to be mutable.
        // It is explicit, its receiver is private and it can be sent once.
        int flags = PendingIntent.FLAG_ONE_SHOT | (Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0);
        Notification.Action.Builder action = new Notification.Action.Builder(
                Icon.createWithResource(context, android.R.drawable.ic_menu_send), "Reply",
                PendingIntent.getBroadcast(context, 8, reply, flags))
                .addRemoteInput(new RemoteInput.Builder(MessageActionReceiver.TEXT).setLabel("Reply").build())
                .setAllowGeneratedReplies(false);
        if (Build.VERSION.SDK_INT >= 28) action.setSemanticAction(Notification.Action.SEMANTIC_ACTION_REPLY);
        if (Build.VERSION.SDK_INT >= 31) action.setAuthenticationRequired(true);
        return action.build();
    }

    /**
     * A thumbs-up on the newest message shown, or sent as a reply of that one character where it cannot be
     * a reaction; either way through the reply outbox and its checks.
     */
    @SuppressWarnings("deprecation")
    private static Notification.Action likeAction(Context context, String account, String thread, String token,
            String message) {
        // A line about a reaction is not a message of its own.
        String target = message == null || message.startsWith(ReactionNews.ID_PREFIX) ? null : message;
        // The message is part of the identity, so a newer one is never answered with an older action's extras.
        Intent like = actionIntent(context, MessageActionReceiver.LIKE, "like/" + token + "/" + target, account,
                thread)
                .putExtra(MessageActionReceiver.TOKEN, token)
                .putExtra(MessageActionReceiver.MESSAGE, target);
        Notification.Action.Builder action = new Notification.Action.Builder(
                Icon.createWithResource(context, android.R.drawable.ic_menu_send), MessageActionReceiver.LIKE_LABEL,
                PendingIntent.getBroadcast(context, 12, like,
                        PendingIntent.FLAG_ONE_SHOT | PendingIntent.FLAG_IMMUTABLE));
        if (Build.VERSION.SDK_INT >= 28) action.setSemanticAction(Notification.Action.SEMANTIC_ACTION_THUMBS_UP);
        if (Build.VERSION.SDK_INT >= 31) action.setAuthenticationRequired(true);
        return action.build();
    }

    @SuppressWarnings("deprecation")
    private static Notification.Action openToReply(Context context, String thread) {
        Intent open = new Intent(context, WebSessionStatusActivity.class)
                .setData(Uri.fromParts("messengpui", "thread/" + thread, null))
                .putExtra(WebSessionStatusActivity.EXTRA_THREAD, thread)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        Notification.Action.Builder action = new Notification.Action.Builder(
                Icon.createWithResource(context, android.R.drawable.ic_menu_send), "Reply",
                PendingIntent.getActivity(context, 2, open,
                        PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
        if (Build.VERSION.SDK_INT >= 31) action.setAuthenticationRequired(true);
        return action.build();
    }

    @SuppressWarnings("deprecation")
    private static Notification.Action readAction(Context context, String account, String thread, String message) {
        Intent read = actionIntent(context, MessageActionReceiver.MARK_READ, "read/" + thread + "/" + message,
                account, thread).putExtra(MessageActionReceiver.MESSAGE, message);
        Notification.Action.Builder action = new Notification.Action.Builder(
                Icon.createWithResource(context, android.R.drawable.ic_menu_view), "Mark as read",
                PendingIntent.getBroadcast(context, 10, read,
                        PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
        if (Build.VERSION.SDK_INT >= 28) action.setSemanticAction(Notification.Action.SEMANTIC_ACTION_MARK_AS_READ);
        return action.build();
    }

    /** Whether Android shows this chat's notification of this account as a bubble now. */
    private static boolean floats(Context context, NotificationManager manager, String account, String thread) {
        if (Build.VERSION.SDK_INT < 30 || !new ChatAlerts(context, account).previews()) return false;
        try {
            for (StatusBarNotification n : manager.getActiveNotifications())
                if (n.getId() == THREAD_ID && (TAG_PREFIX+thread).equals(n.getTag()))
                    return (n.getNotification().flags & Notification.FLAG_BUBBLE) != 0
                            && ShortcutSync.id(account, thread).equals(n.getNotification().getShortcutId());
        } catch (RuntimeException unavailable) { /* Treated as no bubble. */ }
        return false;
    }

    /** Replaces a bubble's notification with one that says nothing and stays out of the shade. */
    private static void empty(Context context, NotificationManager manager, String account, String thread) {
        if (Build.VERSION.SDK_INT < 30) return;
        Bundle old = extras(manager, thread);
        CharSequence title = old == null ? null : old.getCharSequence(Notification.EXTRA_CONVERSATION_TITLE);
        idle(context, manager, account, thread, title == null ? null : title.toString(), false);
    }

    /** Holds the lock. The notice of a floating chat with nothing new. {@code open} has the chat come up. */
    private static void idle(Context context, NotificationManager manager, String account, String thread,
            String title, boolean open) {
        if (Build.VERSION.SDK_INT < 30) return;
        Bundle extras = new Bundle();
        extras.putString(REPLY_ACCOUNT, account);
        extras.putBoolean(BUBBLE_IDLE, true);
        manager.notify(TAG_PREFIX+thread, THREAD_ID, builder(context, account, thread,
                NoticeContent.seen(title, System.currentTimeMillis()), true)
                .setBubbleMetadata(Bubble.of(context, account, thread, true, open))
                // In a group whose sound is left to a summary it does not have, so it never makes one.
                .setGroup(BUBBLE_IDLE).setGroupAlertBehavior(Notification.GROUP_ALERT_SUMMARY)
                .addExtras(extras).build());
    }

    /** Apart, so that older Android never loads it. */
    private static final class Bubble {
        /** In dp, and more than any screen has: Android gives a bubble what there is, as a chat can use it. */
        private static final int TALLEST = 10_000;

        @SuppressWarnings("deprecation")
        static Notification.BubbleMetadata of(Context context, String account, String thread, boolean unseen,
                boolean expanded) {
            // The chat and its account are the address, which nothing added to the intent can change.
            Intent open = new Intent(context, BubbleActivity.class)
                    .setData(Uri.fromParts("messengpui", ShortcutSync.id(account, thread), null));
            // Android fills in a bubble's intent, so from Android 12 it has to be mutable. It is explicit and
            // its activity is private.
            int flags = PendingIntent.FLAG_UPDATE_CURRENT
                    | (Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0);
            return new Notification.BubbleMetadata.Builder(PendingIntent.getActivity(context, 11, open, flags),
                    Icon.createWithResource(context, android.R.drawable.stat_notify_chat))
                    .setDesiredHeight(TALLEST).setSuppressNotification(unseen).setAutoExpandBubble(expanded).build();
        }
    }

    private static Intent actionIntent(Context context, String action, String path, String account, String thread) {
        return new Intent(context, MessageActionReceiver.class).setAction(action)
                .setData(Uri.fromParts("messengpui", path, null))
                .addFlags(Intent.FLAG_RECEIVER_FOREGROUND)
                .putExtra(MessageActionReceiver.ACCOUNT, account)
                .putExtra(MessageActionReceiver.THREAD, thread);
    }

    private static Bundle replyExtras(String account, ActiveNotices.Reply reply) {
        Bundle extras = new Bundle();
        extras.putString(REPLY_ACCOUNT, account);
        extras.putInt(REPLY_STATE, reply.result.ordinal());
        extras.putString(REPLY_TEXT, reply.text);
        extras.putString(REPLY_TITLE, reply.title);
        return extras;
    }

    /** The extras of a chat's posted notification, or null. */
    private static Bundle extras(NotificationManager manager, String thread) {
        try {
            for (StatusBarNotification n : manager.getActiveNotifications())
                if (n.getId() == THREAD_ID && (TAG_PREFIX+thread).equals(n.getTag())) return n.getNotification().extras;
        } catch (RuntimeException unavailable) { /* Treated as not posted. */ }
        return null;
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
        ChatShortcuts.clearLater(context);
        synchronized (RECENT) {
            NotificationManager manager = context.getSystemService(NotificationManager.class);
            if (manager == null) return;
            Set<String> active = RECENT.threads();
            Set<String> posted = posted(manager);
            if (posted != null) active.addAll(posted);
            for (String thread : active) cancelMessages(context, thread);
            manager.cancel(SUMMARY_ID);
            summaryShown = false;
        }
    }

    static void cancelMessages(Context context, String thread) {
        synchronized (RECENT) {
            RECENT.remove(thread);
            NotificationManager manager = context.getSystemService(NotificationManager.class);
            if (manager == null) return;
            manager.cancel(TAG_PREFIX+thread, THREAD_ID);
            syncSummary(manager, Collections.singleton(thread));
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
        ChatShortcuts.clear(context);
        cancelCall(context);
        cancelMissed(context);
        NotificationReplies.signedOut(context);
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        synchronized (RECENT) {
            RECENT.clear();
            BUBBLES.clear();
            summaryShown = false;
        }
        if (manager == null) return;
        manager.cancel(SUMMARY_ID);
        try {
            for (StatusBarNotification posted : manager.getActiveNotifications())
                if (posted.getId() == THREAD_ID && posted.getTag() != null && posted.getTag().startsWith(TAG_PREFIX))
                    manager.cancel(posted.getTag(), THREAD_ID);
        } catch (RuntimeException ignored) { }
    }

}
