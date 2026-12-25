package org.messengpui.nativeapp;

import java.util.Arrays;

/**
 * The rules of the composer's GIF search, with no Android in them: what the lines of the picker say, what a
 * downloaded file is, and how a picked GIF goes out. A GIF is sent as an ordinary animated attachment, by the
 * route that sends a picked photo or video: nothing here sends in a way of its own.
 *
 * <p>The search words go to Messenger (which asks GIPHY), and the chosen file is downloaded from GIPHY's or
 * Meta's own hosts by the native side. Neither a word, a title nor a link is ever logged: {@link #LOG_TAG} lines
 * hold counts and outcomes only.
 *
 * <p>Implementation choice: the words, the grid and the attribution are this client's own, not a capture of
 * Messenger.
 */
final class GifPicker {
    static final String LOG_TAG = "MessengerGifs";
    static final String HINT = "Search GIPHY";
    static final String ATTRIBUTION = "Powered by GIPHY";
    static final String NO_RESULTS = "No GIFs found";
    static final String FAILED = "Couldn\u2019t search GIPHY";
    static final String BUSY = "Searching\u2026";
    static final String NOTICE = "What you type here is sent to Messenger to search GIPHY for GIFs.";
    static final int COLUMNS = 2;
    /** What a GIF is called when it has no title, to a screen reader and in a sent file's name. */
    static final String UNTITLED = "GIF";

    private GifPicker() {}

    /** What a screen reader says of one GIF: its title, else "GIF". */
    static String label(String listed) {
        String text = listed == null ? "" : listed.substring(listed.indexOf('\t') + 1).trim();
        return text.isEmpty() ? UNTITLED : text;
    }

    /**
     * How tall a listed GIF is for its width, from the "200x150" before its title. One that names no size, or
     * an odd one, is held between a flat strip and a tall column so that no cell runs away.
     */
    static float shape(String listed) {
        int cross = listed == null ? -1 : listed.indexOf('x'), end = listed == null ? -1 : listed.indexOf('\t');
        if (cross < 1 || end < cross) return 1;
        try {
            int width = Integer.parseInt(listed.substring(0, cross)), height = Integer.parseInt(listed.substring(cross + 1, end));
            return width <= 0 || height <= 0 ? 1 : Math.max(.5f, Math.min(2, (float) height / width));
        } catch (NumberFormatException none) { return 1; }
    }

    /**
     * The line under the search field. The trending list is not something the person asked for, so when it
     * cannot be read nothing is said until they type.
     *
     * @param trending the list is for no words
     */
    static String status(boolean busy, boolean failed, boolean empty, boolean trending) {
        if (busy) return trending ? "" : BUSY;
        if (failed) return trending ? "" : FAILED;
        return empty && !trending ? NO_RESULTS : "";
    }

    /** Whether the search sends a request for these words: any words, and the trending list for none. */
    static boolean trending(String words) { return words == null || words.trim().isEmpty(); }

    /** A GIF's preview waits for a tap while the network is spared, as a sticker's picture does. */
    static boolean waits(boolean sparing, boolean held, boolean tapped) {
        return StickerList.waits(sparing, held, tapped);
    }

    /** An encrypted chat takes a video that plays as a GIF; a plain one takes the GIF as it is. */
    static boolean prefersVideo(boolean encrypted) { return encrypted; }

    /** What the bytes are by their own header, or null for anything this app does not send as a GIF. */
    static String mime(byte[] raw) {
        if (raw == null || raw.length < 12) return null;
        if (raw[0] == 'G' && raw[1] == 'I' && raw[2] == 'F' && raw[3] == '8'
                && (raw[4] == '7' || raw[4] == '9') && raw[5] == 'a') return "image/gif";
        if (raw[4] == 'f' && raw[5] == 't' && raw[6] == 'y' && raw[7] == 'p') return "video/mp4";
        return null;
    }

    static String fileName(String mime) {
        return "giphy." + ("video/mp4".equals(mime) ? "mp4" : "gif");
    }

    /** Fetches the file of one chosen GIF. Null when it was refused or could not be had. */
    interface Files { byte[] file(boolean preferVideo); }

    /** Makes the form the route takes of the downloaded file; an MP4 plays as a looping GIF in an encrypted chat. */
    interface Shape { NativeSendFlow.File shape(byte[] raw, String mime, String name, boolean encrypted) throws Exception; }

    /** Hands the file to the composer, which asks the chat and the session again. */
    interface Sink { boolean send(NativeSendFlow.File file); }

    enum Outcome { QUEUED, NO_FILE, UNREADABLE, NOT_SHAPED, REFUSED }

    /** What {@link #prepare} made, or why it made nothing. */
    static final class Prepared {
        final NativeSendFlow.File file;
        final Outcome refused;
        private Prepared(NativeSendFlow.File file, Outcome refused) { this.file = file; this.refused = refused; }
    }

    /** Worker only. Downloads the file and shapes it, once. The bytes of what was not shaped are wiped. */
    static Prepared prepare(boolean encrypted, Files files, Shape shape) {
        byte[] raw = null;
        boolean handedOn = false;
        try {
            raw = files.file(prefersVideo(encrypted));
            if (raw == null || raw.length == 0) return new Prepared(null, Outcome.NO_FILE);
            String mime = mime(raw);
            if (mime == null) return new Prepared(null, Outcome.UNREADABLE);
            NativeSendFlow.File made = shape.shape(raw, mime, fileName(mime), encrypted);
            if (made == null) return new Prepared(null, Outcome.NOT_SHAPED);
            handedOn = made.bytes == raw;
            return new Prepared(made, null);
        } catch (Exception | LinkageError | OutOfMemoryError failed) {
            return new Prepared(null, Outcome.NOT_SHAPED);
        } finally {
            // A GIF that was converted leaves its own bytes behind; so does any one that was not used.
            if (raw != null && !handedOn) Arrays.fill(raw, (byte) 0);
        }
    }

    /** Main thread. Hands the prepared file over and wipes it, as the attachment question does once it is closed. */
    static Outcome submit(Prepared prepared, Sink sink) {
        if (prepared.file == null) return prepared.refused;
        try {
            return sink.send(prepared.file) ? Outcome.QUEUED : Outcome.REFUSED;
        } finally {
            Arrays.fill(prepared.file.bytes, (byte) 0);
            Arrays.fill(prepared.file.thumbnail, (byte) 0);
        }
    }

    /** One search, for the log: counts and the kind of failure only. */
    static String searchLine(boolean trending, int results, boolean failed, String why) {
        return "search kind=" + (trending ? "trending" : "words") + " results=" + results
                + " outcome=" + (failed ? "failed" : "ok") + (failed && why != null && !why.isEmpty() ? " why=" + kind(why) : "");
    }

    /** One send, for the log. */
    static String sendLine(boolean encrypted, Outcome outcome) {
        return "send route=" + (encrypted ? "encrypted" : "plain") + " outcome=" + outcome.name().toLowerCase(java.util.Locale.ROOT);
    }

    /** What the picker did while it was open, for the log. */
    static String closeLine(int previews, int broken, boolean sparing) {
        return "closed previews=" + previews + " unavailable=" + broken + " dataSaver=" + sparing;
    }

    /** A failure kind from the native side is a short phrase of letters, digits and spaces; nothing else is logged. */
    private static String kind(String why) {
        StringBuilder safe = new StringBuilder();
        for (int i = 0; i < why.length() && safe.length() < 40; i++) {
            char c = why.charAt(i);
            safe.append(Character.isLetterOrDigit(c) && c < 128 ? c : '_');
        }
        return safe.toString();
    }
}
