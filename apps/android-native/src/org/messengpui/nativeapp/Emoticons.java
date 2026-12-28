package org.messengpui.nativeapp;

import android.content.Context;
import android.content.SharedPreferences;

/** Whether an emoticon such as ":)" becomes an emoji as it is typed. On unless turned off, for the whole app. */
final class Emoticons {
    private static final String KEY = "convert";

    private Emoticons() {}

    static boolean on(Context context) { return preferences(context).getBoolean(KEY, true); }

    static void choose(Context context, boolean on) { preferences(context).edit().putBoolean(KEY, on).apply(); }

    private static SharedPreferences preferences(Context context) {
        return context.getSharedPreferences("emoticons", Context.MODE_PRIVATE);
    }
}
