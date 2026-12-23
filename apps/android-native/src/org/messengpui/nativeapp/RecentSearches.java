package org.messengpui.nativeapp;

import android.content.Context;
import android.content.SharedPreferences;
import java.util.ArrayList;
import java.util.List;

/**
 * The chats last opened from a search, newest first, kept on this device per account. Only chat IDs are
 * kept: no names, no message text and nothing typed. Signing out clears the file.
 */
final class RecentSearches {
    static final int MAX = 10;
    private static final String KEY = "chats";

    private RecentSearches() {}

    static String preferencesName(String account) { return "recent-searches-" + account; }

    static List<String> parse(String saved) {
        List<String> out = new ArrayList<>();
        if (saved == null) return out;
        for (String id : saved.split("\n")) {
            if (!id.isEmpty() && !out.contains(id) && out.size() < MAX) out.add(id);
        }
        return out;
    }

    static String added(String saved, String thread) {
        List<String> ids = parse(saved);
        if (thread == null || thread.isEmpty() || thread.indexOf('\n') >= 0) return String.join("\n", ids);
        ids.remove(thread);
        ids.add(0, thread);
        return String.join("\n", ids.subList(0, Math.min(ids.size(), MAX)));
    }

    static String removed(String saved, String thread) {
        List<String> ids = parse(saved);
        ids.remove(thread);
        return String.join("\n", ids);
    }

    private static SharedPreferences store(Context context, String account) {
        return context.getSharedPreferences(preferencesName(account), Context.MODE_PRIVATE);
    }

    static List<String> list(Context context, String account) {
        return parse(store(context, account).getString(KEY, ""));
    }

    static void add(Context context, String account, String thread) {
        SharedPreferences store = store(context, account);
        store.edit().putString(KEY, added(store.getString(KEY, ""), thread)).apply();
    }

    /** A null {@code thread} clears them all. */
    static void remove(Context context, String account, String thread) {
        SharedPreferences store = store(context, account);
        store.edit().putString(KEY, thread == null ? "" : removed(store.getString(KEY, ""), thread)).apply();
    }
}
