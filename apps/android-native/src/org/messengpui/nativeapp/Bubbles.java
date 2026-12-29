package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.ActivityManager;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.os.Build;
import android.provider.Settings;

/**
 * Whether chats may float over other apps. The person chooses it here for this app, and Android has a switch of
 * its own for the phone and one for each app, which only the person can move.
 */
final class Bubbles {
    private static final String KEY = "on";

    private Bubbles() {}

    /** Android has them from 11 on, and leaves them out on phones with little memory. */
    static boolean supported(Context context) {
        if (Build.VERSION.SDK_INT < 30) return false;
        ActivityManager memory = context.getSystemService(ActivityManager.class);
        return memory == null || !memory.isLowRamDevice();
    }

    /** The choice made here, on unless turned off. */
    static boolean chosen(Context context) { return preferences(context).getBoolean(KEY, true); }

    static void choose(Context context, boolean on) { preferences(context).edit().putBoolean(KEY, on).apply(); }

    private static SharedPreferences preferences(Context context) {
        return context.getSharedPreferences("bubbles", Context.MODE_PRIVATE);
    }

    /** Whether Android lets any chat of this app float. */
    static boolean allowed(Context context) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (Build.VERSION.SDK_INT < 30 || manager == null || !manager.areNotificationsEnabled()) return false;
        if (Build.VERSION.SDK_INT < 31) return manager.areBubblesAllowed();
        return manager.areBubblesEnabled() && manager.getBubblePreference() != NotificationManager.BUBBLE_PREFERENCE_NONE;
    }

    /** Whether this chat floats when asked to. Android can also be set to let only chosen chats do so. */
    static boolean opens(Context context, String shortcut) {
        if (Build.VERSION.SDK_INT < 30 || !allowed(context)) return false;
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager.areBubblesAllowed()) return true;
        NotificationChannel own = manager.getNotificationChannel(MessageNotifier.CHANNEL_MESSAGES, shortcut);
        return own != null && shortcut.equals(own.getConversationId()) && own.canBubble();
    }

    /** Whether Android is set to let only the chats float that were chosen there one by one. */
    static boolean selected(Context context) {
        return Build.VERSION.SDK_INT >= 31 && allowed(context) && context.getSystemService(NotificationManager.class)
                .getBubblePreference() == NotificationManager.BUBBLE_PREFERENCE_SELECTED;
    }

    /**
     * Android's page of one chat, with the switch that chooses it. That page needs the chat to have a channel of its
     * own, and a shortcut, which {@link ChatShortcuts#ensure} makes.
     */
    static boolean settings(Activity from, String shortcut, String name) {
        if (Build.VERSION.SDK_INT < 30) return false;
        NotificationManager manager = from.getSystemService(NotificationManager.class);
        try {
            NotificationChannel all = manager.getNotificationChannel(MessageNotifier.CHANNEL_MESSAGES),
                    own = manager.getNotificationChannel(MessageNotifier.CHANNEL_MESSAGES, shortcut);
            if (all == null) return false;
            if (own == null || !shortcut.equals(own.getConversationId())) {
                // As Android makes one itself, so that the chat goes on to sound as the others do.
                own = new NotificationChannel(MessageNotifier.CHANNEL_MESSAGES + ":" + shortcut, name == null || name.isEmpty() ? "Chat" : name,
                        all.getImportance());
                own.setConversationId(MessageNotifier.CHANNEL_MESSAGES, shortcut);
                own.setSound(all.getSound(), all.getAudioAttributes());
                own.enableVibration(all.shouldVibrate());
                own.setVibrationPattern(all.getVibrationPattern());
                own.enableLights(all.shouldShowLights());
                own.setShowBadge(all.canShowBadge());
                manager.createNotificationChannel(own);
            }
            from.startActivity(new Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, from.getPackageName())
                    .putExtra(Settings.EXTRA_CHANNEL_ID, own.getId()).putExtra(Settings.EXTRA_CONVERSATION_ID, shortcut));
            return true;
        } catch (RuntimeException unavailable) { return false; }
    }

    /**
     * Android's page of this app's bubbles, which also turns them on for the phone. With notifications off that
     * page has nothing to choose, so theirs opens.
     */
    static boolean settings(Activity from) {
        NotificationManager manager = from.getSystemService(NotificationManager.class);
        boolean notifies = manager != null && manager.areNotificationsEnabled();
        try {
            from.startActivity(new Intent(notifies ? Settings.ACTION_APP_NOTIFICATION_BUBBLE_SETTINGS
                    : Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                    .putExtra(Settings.EXTRA_APP_PACKAGE, from.getPackageName()));
            return true;
        } catch (RuntimeException unavailable) { return false; }
    }
}
