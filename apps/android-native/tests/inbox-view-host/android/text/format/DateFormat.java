package android.text.format;

import android.content.Context;
import java.text.SimpleDateFormat;
import java.util.Locale;

/** The device's clock setting and patterns, as fixed values: a 24-hour clock and the skeleton itself. */
public final class DateFormat {
    public static java.text.DateFormat getTimeFormat(Context context) {
        return new SimpleDateFormat("HH:mm", Locale.US);
    }

    public static String getBestDateTimePattern(Locale locale, String skeleton) {
        if (skeleton.endsWith("Hm")) return getBestDateTimePattern(locale, skeleton.substring(0, skeleton.length() - 2)) + " HH:mm";
        return "MMMd".equals(skeleton) ? "MMM d" : "yMMMd".equals(skeleton) ? "MMM d, y" : skeleton;
    }

    public static boolean is24HourFormat(Context context) { return true; }
}
