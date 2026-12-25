package org.messengpui.nativeapp;

import java.util.Locale;

/** The first link of a text being written, and the card made for it. No Android types. */
final class LinkDraft {
    private static final String BEFORE = "(<[{\"'\u201c\u2018\u00ab", AFTER = ".,!?;:)>]}\"'\u201d\u2019\u00bb\u2026";

    private LinkDraft() {}

    /** What a page says of itself, and what goes along with the message. */
    static final class Card {
        /** The link as it stands in the text. */
        final String matched;
        final String url, host, title, description;
        /** Its picture as a small JPEG, or null. */
        final byte[] jpeg;
        final int width, height;

        Card(String matched, String url, String host, String title, String description, byte[] jpeg, int width, int height) {
            this.matched = matched;
            this.url = url;
            this.host = host;
            this.title = title;
            this.description = description;
            this.jpeg = jpeg;
            this.width = width;
            this.height = height;
        }

        Card with(byte[] picture, int wide, int high) {
            return new Card(matched, url, host, title, description, picture, wide, high);
        }
    }

    /**
     * The first web address of a text as it is written there, or null. Only what is clearly meant as one:
     * with {@code http}, {@code https} or {@code www.}, or a host with a path. Its site is visited without
     * another question, so a missing space after a full stop must not count.
     */
    static String first(String text) {
        if (text == null || text.indexOf('.') < 0) return null;
        for (int at = 0; at < text.length(); ) {
            int end = at;
            while (end < text.length() && !Character.isWhitespace(text.charAt(end))) end++;
            String word = trimmed(text.substring(at, end));
            if (isLink(word)) return word;
            at = end + 1;
        }
        return null;
    }

    private static String trimmed(String word) {
        int from = 0, to = word.length();
        while (from < to && BEFORE.indexOf(word.charAt(from)) >= 0) from++;
        while (to > from && AFTER.indexOf(word.charAt(to - 1)) >= 0) {
            // A bracket that the address opened itself is part of it.
            if (word.charAt(to - 1) == ')' && word.lastIndexOf('(', to - 1) >= from) break;
            to--;
        }
        return word.substring(from, to);
    }

    private static boolean isLink(String word) {
        String low = word.toLowerCase(Locale.ROOT);
        int host = low.startsWith("https://") ? 8 : low.startsWith("http://") ? 7 : 0;
        int end = host;
        while (end < low.length() && "/?#:".indexOf(low.charAt(end)) < 0) end++;
        String name = low.substring(host, end);
        int dot = name.lastIndexOf('.');
        if (name.indexOf('@') >= 0 || dot <= 0 || dot == name.length() - 1 || name.contains("..")) return false;
        if (host > 0) return true;
        if (name.startsWith("www.")) return dot > 4;
        if (end >= low.length() || low.charAt(end) != '/') return false;
        for (int i = dot + 1; i < name.length(); i++) if (!Character.isLetter(name.charAt(i))) return false;
        return name.length() - dot > 2;
    }

    /** The address to open for a link as it was written. */
    static String address(String link) {
        String low = link.toLowerCase(Locale.ROOT);
        return low.startsWith("http://") || low.startsWith("https://") ? link : "https://" + link;
    }
}
