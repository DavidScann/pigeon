package org.messengpui.nativeapp;

import java.util.Locale;

/**
 * The link card or shared post of one message. The native reader builds it from text and an address that
 * were already checked: {@link #url} is plain http or https or empty, and {@link #host} is read from it, never
 * from what the sender claims. No Android types.
 */
final class LinkCard {
    final String title, subtitle, url, host;
    /** A shared post, reel or story rather than a link. */
    final boolean shared;
    /** How many cards the message carried. Only the first is shown. */
    final int count;
    /** There is a preview picture to ask for. */
    final boolean picture;

    LinkCard(String title, String subtitle, String url, String host, boolean shared, int count, boolean picture) {
        this.title = title == null ? "" : title;
        this.subtitle = subtitle == null ? "" : subtitle;
        this.url = url == null ? "" : url;
        this.host = host == null ? "" : host;
        this.shared = shared;
        this.count = count;
        this.picture = picture;
    }

    /** What stands for a message without text. */
    String label() {
        if (!title.isEmpty()) return title;
        return shared ? "Shared post" : "Link";
    }

    /** "+2" when the message has more cards than the one shown, else empty. */
    String more() { return count > 1 ? "+" + (count - 1) : ""; }

    boolean openable() {
        return !host.isEmpty() && (url.startsWith("https://") || url.startsWith("http://"));
    }

    /**
     * The text of a copy sent elsewhere: the message text, then the address unless the text already has it.
     * With neither, the title.
     */
    String asText(String body) {
        String text = body == null ? "" : body;
        if (!openable()) return text.isEmpty() ? title : text;
        if (holds(text, url)) return text;
        return text.isEmpty() ? url : text + "\n" + url;
    }

    /** The same comparison the store makes: however the scheme and the last slash were typed. */
    static boolean holds(String text, String url) {
        String bare = url.startsWith("https://") ? url.substring(8) : url.startsWith("http://") ? url.substring(7) : url;
        while (bare.endsWith("/")) bare = bare.substring(0, bare.length() - 1);
        return !bare.isEmpty() && text.toLowerCase(Locale.ROOT).contains(bare.toLowerCase(Locale.ROOT));
    }

    /** What a screen reader says for the whole card. */
    String describe() {
        StringBuilder said = new StringBuilder(shared ? "Shared post" : "Link");
        for (String part : new String[]{title, subtitle, host}) if (!part.isEmpty()) said.append(". ").append(part);
        if (count > 1) said.append(". ").append(count - 1).append(" more");
        if (openable()) said.append(". Tap to open");
        return said.toString();
    }
}
