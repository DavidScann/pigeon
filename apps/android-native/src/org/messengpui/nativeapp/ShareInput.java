package org.messengpui.nativeapp;

import java.nio.charset.StandardCharsets;

/** What another app may hand over to send. No Android types, so a host test can check the refusals. */
final class ShareInput {
    /** The composer's limit, in UTF-8 bytes. */
    static final int MAX_TEXT = 20_000;
    /** Files in one share. Implementation choice. */
    static final int MAX_FILES = 30;

    private ShareInput() {}

    /** The text to offer, or null when there is none or it is too long for one message. */
    static String text(CharSequence value) {
        if (value == null) return null;
        String text = value.toString().trim();
        return text.isEmpty() || text.length() > MAX_TEXT
                || text.getBytes(StandardCharsets.UTF_8).length > MAX_TEXT ? null : text;
    }

    /** Empty is fine, null means the user must shorten or correct the caption. */
    static String caption(CharSequence value) {
        if (value == null) return "";
        String words = value.toString().trim();
        if (words.isEmpty()) return "";
        if (words.length() > MAX_TEXT || !StandardCharsets.UTF_8.newEncoder().canEncode(words)) return null;
        return text(words);
    }

    /**
     * Whether a file address may be read. A plain path is refused, and so is this app's own storage: this app
     * can read that whoever asks, so another app could otherwise have a private file offered for sending.
     *
     * @param authority as written in the address
     * @param provider the package that serves the authority, or null when nothing does
     */
    static boolean readable(String scheme, String authority, String provider, String self) {
        if (!"content".equals(scheme) || authority == null || authority.isEmpty() || provider == null) return false;
        return !provider.equals(self) && !authority.equalsIgnoreCase(self + ".capture");
    }

    /** The authority without the user part Android puts before it for another profile. */
    static String authority(String written) {
        return written == null ? null : written.substring(written.lastIndexOf('@') + 1);
    }

    /** What the list says it will send, how much of the share is missing from that, and what was made smaller. */
    static String label(int opened, int shared, int smaller) {
        String files = opened == 1 ? "1 file" : opened + " files";
        int missing = shared - opened;
        String line = missing == 0 ? files : files + " selected. Skipped " + missing + " (unreadable, over "
                + LargeAttachment.ENCRYPTED / 1_000_000 + " MB, or no room).";
        if (smaller == 0) return line;
        return line + (missing == 0 ? " \u00b7 " : " ") + (smaller == 1 ? "1 picture" : smaller + " pictures")
                + " made smaller";
    }

    /** What is said above the chats when a file is too large for some of them, or null. */
    static String routeNote(long largest) {
        return largest <= LargeAttachment.PLAIN ? null : "Files over " + LargeAttachment.PLAIN / 1_000_000
                + " MB go to end-to-end encrypted chats only.";
    }

    /** The stored kind a file of this type is sent as. */
    static int kind(String mime) {
        return mime.startsWith("image/") ? NativeInbox.KIND_IMAGE : mime.startsWith("video/") ? NativeInbox.KIND_VIDEO
                : mime.startsWith("audio/") ? NativeInbox.KIND_AUDIO : NativeInbox.KIND_DOCUMENT;
    }

    /** The provider's type, else the sender's if it names one, else plain bytes. */
    static String mime(String provided, String claimed) {
        for (String type : new String[]{ provided, claimed })
            if (type != null && type.matches("[A-Za-z0-9][A-Za-z0-9.+_-]*/[A-Za-z0-9][A-Za-z0-9.+_-]*"))
                return type.toLowerCase(java.util.Locale.ROOT);
        return "application/octet-stream";
    }
}
