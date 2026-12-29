package org.messengpui.nativeapp;

import android.content.Context;
import android.content.SharedPreferences;

/** On-device message notification preferences. These never change server
 * settings, call alerts, read marks, typing or message delivery. */
final class ChatAlerts {
    static final long ALWAYS = Long.MAX_VALUE;
    static final long MINUTE = 60_000L;
    static final long[] DURATIONS = {15*MINUTE, 60*MINUTE, 8*60*MINUTE, 24*60*MINUTE, ALWAYS};
    static final String[] LABELS = {"15 minutes", "1 hour", "8 hours", "24 hours", "Until I turn them back on"};
    private static final String HIDE = "hide_previews";
    private final Context context;
    private final SharedPreferences preferences;
    private AccountMute accountMute;

    /** The mute set on the account, which applies to message notifications besides the one on this device. */
    interface AccountMute { boolean muted(String thread); }

    ChatAlerts(Context context, String account) {
        this.context = context;
        this.preferences = context.getSharedPreferences(file(account), Context.MODE_PRIVATE);
    }

    static String file(String account) {
        if (NativeSendSetting.key(account)==null) throw new IllegalArgumentException("Invalid notification owner");
        return "chat-alerts-" + account;
    }

    static String key(String thread) {
        if (thread == null || thread.isEmpty()) throw new IllegalArgumentException("Invalid notification chat");
        return "mute." + ChatMedia.avatarKey(thread);
    }

    static long until(long now, long duration) {
        if (now < 0 || duration <= 0) return 0;
        return duration >= ALWAYS-now ? ALWAYS : now+duration;
    }

    static boolean silent(long until, long now) {
        return until == ALWAYS || until > now && now >= 0;
    }

    void accountMute(AccountMute source) { accountMute = source; }

    /** Reads the inbox. False when unknown, so a failed read never hides a message. */
    boolean accountMuted(String thread) {
        try { return accountMute != null && accountMute.muted(thread); }
        catch (RuntimeException | LinkageError unavailable) { return false; }
    }

    boolean muted(String thread) {
        String k = key(thread);
        long expires = preferences.getLong(k,0);
        return silent(expires, System.currentTimeMillis());
    }

    void mute(String thread, long duration) {
        SharedPreferences.Editor editor = preferences.edit();
        if (duration <= 0) editor.remove(key(thread));
        else editor.putLong(key(thread),until(System.currentTimeMillis(),duration));
        editor.apply();
    }

    /** A second key beside {@link #key}, for the choice to hear of mentions in a muted chat. */
    static String mentionKey(String thread) { return "mention." + key(thread).substring("mute.".length()); }

    /** Whether a muted chat still tells of mentions and replies. Off until chosen. */
    boolean mentionsWhenMuted(String thread) { return preferences.getBoolean(mentionKey(thread), false); }

    void mentionsWhenMuted(String thread, boolean on) {
        SharedPreferences.Editor editor = preferences.edit();
        if (on) editor.putBoolean(mentionKey(thread), true);
        else editor.remove(mentionKey(thread));
        editor.apply();
    }

    /** Without a choice of its own, an account shows none past the app lock, which is for all of them. */
    boolean previews() { return !preferences.getBoolean(HIDE, LockGate.on(context)); }
    void previews(boolean show) { preferences.edit().putBoolean(HIDE,!show).apply(); }
    void clear() { preferences.edit().clear().apply(); }
}
