package org.messengpui.nativeapp;

/**
 * What a link from outside asks for. No Android types.
 *
 * <p>Another app wrote the text, so only exact forms pass: known schemes and hosts, and one username, number or
 * invite link hash in the path. The query and the fragment are never read, so a link cannot fill in, send or confirm anything.
 */
final class IncomingLink {
    static final int MAX_LENGTH = 2048;

    /** The number the link names, or null when it names a username. */
    final String thread;
    /** A web address made again from the parts that passed, for a browser. */
    final String web;
    /** The username of an {@code m.me} link, the one form that is matched against saved contacts; else null. */
    final String username;
    /** The hash of a group's invite link, which names no chat until it is joined; else null. */
    final String join;

    private IncomingLink(String thread, String web, String username) { this(thread, web, username, null); }

    private IncomingLink(String thread, String web, String username, String join) {
        this.thread = thread;
        this.web = web;
        this.username = username;
        this.join = join;
    }

    /** Null for anything that is not one of the forms. */
    static IncomingLink parse(String link) {
        if (link == null || link.length() > MAX_LENGTH) return null;
        int colon = link.indexOf("://");
        if (colon < 0) return null;
        String scheme = link.substring(0, colon);
        int start = colon + 3, path = start;
        while (path < link.length() && "/?#".indexOf(link.charAt(path)) < 0) path++;
        int end = path;
        while (end < link.length() && "?#".indexOf(link.charAt(end)) < 0) end++;
        // Compared exactly: a user, a port or a look-alike letter makes it another host.
        String host = link.substring(start, path), prefix = "/", web;
        if (scheme.equals("fb-messenger")) {
            if (!host.equals("user") && !host.equals("user-thread") && !host.equals("thread")) return null;
            web = "https://www.facebook.com/messages/t/";
        } else if (!scheme.equals("https") && !scheme.equals("http")) {
            return null;
        } else if (host.equals("m.me")) {
            web = "https://m.me/";
        } else if (host.equals("messenger.com") || host.equals("www.messenger.com")) {
            prefix = "/t/";
            web = "https://www.messenger.com/t/";
        } else if (host.equals("facebook.com") || host.equals("www.facebook.com") || host.equals("m.facebook.com")) {
            prefix = "/messages/t/";
            web = "https://www.facebook.com/messages/t/";
        } else {
            return null;
        }
        String rest = link.substring(path, end);
        // A group's invite link, on the two hosts that write one.
        if ((web.equals("https://m.me/") || web.equals("https://www.messenger.com/t/")) && rest.startsWith("/j/")) {
            String hash = rest.substring(3);
            if (hash.endsWith("/")) hash = hash.substring(0, hash.length() - 1);
            String site = host.equals("m.me") ? "https://m.me/j/" : "https://www.messenger.com/j/";
            return hash(hash) ? new IncomingLink(null, site + hash, null, hash) : null;
        }
        if (!rest.startsWith(prefix)) return null;
        String name = rest.substring(prefix.length());
        if (name.endsWith("/")) name = name.substring(0, name.length() - 1);
        if (number(name)) return new IncomingLink(name, web + name, null);
        if (!username(name)) return null;
        return new IncomingLink(null, web + name, host.equals("m.me") ? name : null);
    }

    /** As {@code gateway/join.rs}: a short run of letters, digits, {@code -} and {@code _}. */
    private static boolean hash(String value) {
        if (value.length() < 4 || value.length() > 64) return false;
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            if (!(c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '-' || c == '_'))
                return false;
        }
        return true;
    }

    private static boolean number(String value) {
        if (value.isEmpty() || value.length() > 20) return false;
        for (int i = 0; i < value.length(); i++) if (value.charAt(i) < '0' || value.charAt(i) > '9') return false;
        return true;
    }

    /** Letters, digits and periods, with at least one letter. */
    private static boolean username(String value) {
        if (value.isEmpty() || value.length() > 64 || value.charAt(0) == '.') return false;
        boolean letter = false;
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            if (c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z') letter = true;
            else if (c != '.' && (c < '0' || c > '9')) return false;
        }
        return letter;
    }
}
