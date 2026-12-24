package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;
import java.util.function.LongFunction;

/**
 * A shared place, a contact card, a received poll's words and a message's earlier texts, as the native reader hands them
 * over. All of it came from someone else, so it is checked again here. No Android types.
 */
final class ReadableContent {
    private ReadableContent() {}

    /** A poll card holds no more options than the store does. */
    static final int MAX_OPTIONS = 32;
    static final String SHARED = "Shared location", LIVE = "Live location", OPEN_MAPS = "Open in maps",
            NO_VOTES = "Votes can’t be shown here.", NO_VOTING = "You can’t vote here yet.", HISTORY = "Edit history";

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

    /** A contact card holds no more numbers and addresses than the store does. */
    static final int MAX_DETAILS = 8;
    static final String CONTACT = "Contact", ADD_CONTACT = "Add to contacts";
    /** The extra names of Android's new-contact screen, in the order it fills them. */
    static final String[] PHONE_EXTRAS = {"phone", "secondary_phone", "tertiary_phone"},
            EMAIL_EXTRAS = {"email", "secondary_email", "tertiary_email"};

    static final class Detail {
        final boolean email;
        final String value;

        private Detail(boolean email, String value) {
            this.email = email;
            this.value = value;
        }

        String label() { return (email ? "Send email · " : "Call ") + value; }

        /**
         * What the dialler or the email app is given: the digits (with a leading {@code +}) or the address,
         * which {@code Uri.fromParts} then encodes.
         */
        String target() {
            if (email) return value;
            StringBuilder digits = new StringBuilder(value.startsWith("+") ? "+" : "");
            for (int i = 0; i < value.length(); i++) {
                char c = value.charAt(i);
                if (c >= '0' && c <= '9') digits.append(c);
            }
            return digits.toString();
        }
    }

    static final class Contact {
        /** Empty when the card gives none. */
        final String name;
        final List<Detail> details;

        private Contact(String name, List<Detail> details) {
            this.name = name;
            this.details = details;
        }

        /** The name, then "p" (number) or "e" (mail address) and the value, in turn. Null for anything else. */
        static Contact parse(String[] values) {
            if (values == null || values.length < 3 || values.length % 2 == 0
                    || values.length > 1 + 2 * MAX_DETAILS) return null;
            for (String value : values) if (value == null) return null;
            List<Detail> details = new ArrayList<>();
            for (int i = 1; i < values.length; i += 2) {
                boolean email = "e".equals(values[i]);
                if (!email && !"p".equals(values[i])) return null;
                if (!(email ? email(values[i + 1]) : phone(values[i + 1]))) return null;
                details.add(new Detail(email, values[i + 1]));
            }
            return new Contact(values[0].trim(), details);
        }

        String title() { return name.isEmpty() ? CONTACT : name; }

        /** What Android's new-contact screen is filled with. It saves nothing until the person does. */
        java.util.Map<String, String> extras() {
            java.util.Map<String, String> extras = new java.util.LinkedHashMap<>();
            if (!name.isEmpty()) extras.put("name", name);
            int phones = 0, emails = 0;
            for (Detail detail : details) {
                String[] slots = detail.email ? EMAIL_EXTRAS : PHONE_EXTRAS;
                int at = detail.email ? emails++ : phones++;
                if (at < slots.length) extras.put(slots[at], detail.value);
            }
            return extras;
        }
    }

    /** The same rule as Rust's {@code phone}: 5 to 15 digits, and nothing a dialler reads as a command. */
    static boolean phone(String text) {
        if (text.length() > 40) return false;
        int digits = 0;
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            if (c >= '0' && c <= '9') digits++;
            else if (!(c == '+' && i == 0) && " -.()".indexOf(c) < 0) return false;
        }
        return digits >= 5 && digits <= 15;
    }

    private static final java.util.regex.Pattern EMAIL = java.util.regex.Pattern.compile(
            "[A-Za-z0-9._+-]+@[A-Za-z0-9-]+(\\.[A-Za-z0-9-]+)+");

    static boolean email(String text) { return text.length() <= 254 && EMAIL.matcher(text).matches(); }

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
