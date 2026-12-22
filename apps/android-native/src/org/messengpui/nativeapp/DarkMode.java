package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.UiModeManager;
import android.content.Context;
import android.content.SharedPreferences;
import android.content.res.Configuration;
import android.os.Build;
import android.view.ContextThemeWrapper;

/**
 * Dark mode: On, Off or the system's setting. The choice belongs to the device, not to an account, so
 * Log out leaves it. An activity applies it to its own configuration before any resource is read, so
 * its theme, its dialogs and {@link Palette#forUiMode} all follow without being told.
 */
final class DarkMode {
    enum Choice {
        ON("On"), OFF("Off"), SYSTEM("System");

        final String label;

        Choice(String label) { this.label = label; }
    }

    /** What the choice needs from a preference store, so a host test can stand in for Android. */
    interface Store {
        String get();
        void put(String value);
    }

    private static final String FILE = "appearance", KEY = "dark_mode";

    private DarkMode() {}

    static Store of(Context context) {
        final SharedPreferences preferences = context.getSharedPreferences(FILE, Context.MODE_PRIVATE);
        return new Store() {
            @Override public String get() { return preferences.getString(KEY, null); }
            @Override public void put(String value) { preferences.edit().putString(KEY, value).apply(); }
        };
    }

    /** System until the person chose, and for anything unreadable. */
    static Choice choice(Store store) {
        String saved = store.get();
        for (Choice choice : Choice.values()) if (choice.name().equals(saved)) return choice;
        return Choice.SYSTEM;
    }

    static void save(Store store, Choice choice) { store.put(choice.name()); }

    /** The night bits a choice puts over the system's, or 0 for none. */
    static int night(Choice choice) {
        return choice == Choice.ON ? Configuration.UI_MODE_NIGHT_YES
                : choice == Choice.OFF ? Configuration.UI_MODE_NIGHT_NO : 0;
    }

    /** Whether the screens change color when {@code next} replaces what they show now. */
    static boolean changes(int shownUiMode, Choice next, int systemUiMode) {
        int night = night(next) != 0 ? night(next) : systemUiMode & Configuration.UI_MODE_NIGHT_MASK;
        return (shownUiMode & Configuration.UI_MODE_NIGHT_MASK) != night;
    }

    /** Only the night bits; null for System. */
    static Configuration override(Choice choice) {
        if (night(choice) == 0) return null;
        Configuration configuration = new Configuration();
        // A new Configuration carries a font scale of 1, which would undo the person's large text.
        configuration.fontScale = 0;
        configuration.uiMode = night(choice);
        return configuration;
    }

    /** Call from {@code attachBaseContext}, after the super call. */
    static void attach(ContextThemeWrapper activity, Context base) {
        Configuration configuration = override(choice(of(base)));
        if (configuration != null) activity.applyOverrideConfiguration(configuration);
    }

    /** Saves a new choice and redraws the activity if its colors change with it. */
    static void apply(Activity activity, Choice next) {
        save(of(activity), next);
        if (Build.VERSION.SDK_INT >= 31) {
            // Android keeps this for the app, so it also colors the splash screen of a cold start. It
            // recreates the activity itself when the night mode changes.
            UiModeManager manager = activity.getSystemService(UiModeManager.class);
            if (manager != null) manager.setApplicationNightMode(next == Choice.ON ? UiModeManager.MODE_NIGHT_YES
                    : next == Choice.OFF ? UiModeManager.MODE_NIGHT_NO : UiModeManager.MODE_NIGHT_AUTO);
        } else if (changes(activity.getResources().getConfiguration().uiMode, next,
                activity.getApplicationContext().getResources().getConfiguration().uiMode)) {
            activity.recreate();
        }
    }
}
