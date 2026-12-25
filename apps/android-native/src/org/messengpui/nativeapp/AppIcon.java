package org.messengpui.nativeapp;

import android.content.ComponentName;
import android.content.Context;
import android.content.pm.PackageManager;

/** Which of the app's icons the launcher shows. Android keeps the choice, as two doors to the same first screen. */
final class AppIcon {
    static final String[] LABELS = {"Pigeon", "Outline"};
    private static final String[] DOORS = {"PigeonIcon", "OutlineIcon"};

    private AppIcon() {}

    static int chosen(Context context) {
        return context.getPackageManager().getComponentEnabledSetting(door(context, 1))
                == PackageManager.COMPONENT_ENABLED_STATE_ENABLED ? 1 : 0;
    }

    static void choose(Context context, int index) {
        if (index == chosen(context)) return;
        // The new one first, so that the app is never without an icon.
        set(context, index, PackageManager.COMPONENT_ENABLED_STATE_ENABLED);
        set(context, 1 - index, PackageManager.COMPONENT_ENABLED_STATE_DISABLED);
    }

    private static void set(Context context, int index, int state) {
        context.getPackageManager().setComponentEnabledSetting(door(context, index), state, PackageManager.DONT_KILL_APP);
    }

    private static ComponentName door(Context context, int index) {
        return new ComponentName(context.getPackageName(), "org.messengpui.nativeapp." + DOORS[index]);
    }
}
