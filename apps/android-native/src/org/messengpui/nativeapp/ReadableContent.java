package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;
import java.util.function.LongFunction;

/**
 * A shared place, a received poll's words and a message's earlier texts, as the native reader hands them
 * over. All of it came from someone else, so it is checked again here. No Android types.
 */
final class ReadableContent {
    private ReadableContent() {}

    /** A poll card holds no more options than the store does. */
    static final int MAX_OPTIONS = 32;
    static final String SHARED = "Shared location", LIVE = "Live location", OPEN_MAPS = "Open in maps",
            NO_VOTES = "Votes can’t be shown here.", HISTORY = "Edit history";

    static final class Place {
        /** Ten-millionths of a degree. */
        final int latitude, longitude;
        /** Empty when the sender gave none. */
        final String name, address;
        final boolean live;

        private Place(int latitude, int longitude, String name, String address, boolean live) {
            this.latitude = latitude;
            this.longitude = longitude;
            this.name = name;
            this.address = address;
            this.live = live;
        }

        /** Latitude, longitude, name, address and "1" when live. Null for anything else. */
        static Place parse(String[] values) {
            if (values == null || values.length != 5) return null;
            for (String value : values) if (value == null) return null;
            try {
                int latitude = Integer.parseInt(values[0]), longitude = Integer.parseInt(values[1]);
                if (latitude < -900_000_000 || latitude > 900_000_000
                        || longitude < -1_800_000_000 || longitude > 1_800_000_000) return null;
                return new Place(latitude, longitude, values[2].trim(), values[3].trim(), "1".equals(values[4]));
            } catch (NumberFormatException damaged) {
                return null;
            }
        }

        String title() {
            if (!name.isEmpty()) return name;
            return live ? LIVE : SHARED;
        }

        /** The address, or where neither it nor a name was given, the coordinates. */
        String detail() {
            if (!address.isEmpty()) return address;
            return name.isEmpty() ? degrees(latitude, 5) + ", " + degrees(longitude, 5) : "";
        }

        /**
         * A live location is where the person was when they sent it, and is never shown as where they are
         * now. {@code received} is when the message came.
         */
        String liveLine(String received) {
            if (!live) return "";
            return LIVE + " · received " + received + ". Not updated here.";
        }

        /** For another app's map. Only the two numbers leave this one: no name, address or chat. */
        String geoUri() {
            String point = degrees(latitude, 7) + "," + degrees(longitude, 7);
            return "geo:" + point + "?q=" + point;
        }

        /** Written from the integer, so no locale turns the point into a comma. */
        private static String degrees(int tenMillionths, int places) {
            long value = Math.abs((long) tenMillionths);
            String fraction = Long.toString(10_000_000L + value % 10_000_000L).substring(1, 1 + places);
            return (tenMillionths < 0 ? "-" : "") + value / 10_000_000L + "." + fraction;
        }
    }

    static final class Poll {
        final String question;
        final List<String> options;

        private Poll(String question, List<String> options) {
            this.question = question;
            this.options = options;
        }

        /** The question, then each option. Null for anything else. */
        static Poll parse(String[] values) {
            if (values == null || values.length < 2 || values.length > 1 + MAX_OPTIONS) return null;
            for (String value : values) if (value == null || value.isEmpty()) return null;
            List<String> options = new ArrayList<>(values.length - 1);
            for (int i = 1; i < values.length; i++) options.add(values[i]);
            return new Poll(values[0], options);
        }
    }

    /**
     * The earlier texts of a message, oldest first, each under the time of the edit that replaced it.
     * {@code pairs} is that time (0 when unknown) and the text, in turn. Empty when there are none.
     */
    static String history(String[] pairs, LongFunction<String> time) {
        if (pairs == null || pairs.length % 2 != 0) return "";
        StringBuilder all = new StringBuilder();
        for (int i = 0; i < pairs.length; i += 2) {
            if (pairs[i] == null || pairs[i + 1] == null) return "";
            long replaced;
            try {
                replaced = Long.parseLong(pairs[i]);
            } catch (NumberFormatException damaged) {
                return "";
            }
            if (all.length() > 0) all.append("\n\n");
            all.append(replaced > 0 ? "Until " + time.apply(replaced) : "Earlier").append('\n').append(pairs[i + 1]);
        }
        return all.toString();
    }
}
