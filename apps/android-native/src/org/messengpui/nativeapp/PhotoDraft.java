package org.messengpui.nativeapp;

import java.util.Arrays;
import java.util.List;

/**
 * A photo being edited: the file as it was picked, what has been done to it and where the editor stood.
 * It lives in memory only, is handed to the next screen when the phone turns, and is wiped when the photo
 * is sent or dropped, the chat screen is taken down, or the account signs out. No Android types. Main thread.
 */
final class PhotoDraft {
    /** The tool in hand. */
    static final int NONE = 0, CUT = 1, DRAW = 2, TEXT = 3;

    final String thread, title, type;
    /** Whether {@link MediaCleaner} left nothing to warn about. */
    final boolean clean;
    /** The picked file as it would be sent unedited. Never changed. */
    private byte[] file;
    /** Null until the picture's size is known. */
    PhotoEdit edit;
    /** The steps as they were when the editor was opened, to go back to if it is left. */
    private List<PhotoEdit.Step> entry;
    /** Typed under the picture in the confirm. */
    String caption = "";
    /** The photo quality chosen before opening the editor. */
    boolean hd = true;
    /** "View once" as it was left, for the question after editing. A new pick starts off. */
    boolean once;
    int tool = NONE, color = 2, width = 1, size = 1, side = PhotoEdit.LEFT;
    /** A cut being framed, in view fractions, or null. */
    float[] frame;
    /** Words being typed, or null. */
    String typing;
    /** Words typed and being placed, or null, and where their middle is. */
    String placing;
    float placeX = 0.5f, placeY = 0.5f;
    /** The editor is up, or on its way up, and not the confirmation. */
    boolean editing;

    /** {@code file} becomes the draft's own, to wipe. */
    PhotoDraft(String thread, String title, String type, boolean clean, byte[] file) {
        this.thread = thread;
        this.title = title;
        this.type = type;
        this.clean = clean;
        this.file = file;
    }

    /** A copy of the picked file for the caller, who wipes it, or null once released. */
    byte[] copy() { return file == null ? null : file.clone(); }

    boolean released() { return file == null; }

    boolean changed() { return edit != null && edit.changed(); }

    /** The editor opens: remembers what to go back to. */
    void enter() { if (edit != null) entry = edit.snapshot(); }

    /** Whether leaving the editor now would lose something done since it was opened. */
    boolean unsaved() {
        if (placing != null || typing != null && !typing.trim().isEmpty()) return true;
        if (frame != null && !Arrays.equals(frame, PhotoEdit.frame())) return true;
        return edit != null && entry != null && !edit.snapshot().equals(entry);
    }

    /** Puts back what was there when the editor was opened. */
    void revert() {
        if (edit != null && entry != null) edit.restore(entry);
        settle();
    }

    /** Drops what was only half done. */
    void settle() {
        frame = null;
        typing = placing = null;
        placeX = placeY = 0.5f;
    }

    /** Takes up what was half done: a framed cut, or words being placed. What is shown is what is sent. */
    void finish() {
        if (edit == null) return;
        if (frame != null) edit.cut(frame[0], frame[1], frame[2], frame[3]);
        if (placing != null)
            edit.words(placing, placeX, placeY, PhotoEdit.COLORS[color], PhotoEdit.SIZES[size]);
        settle();
    }

    void release() {
        if (file != null) Arrays.fill(file, (byte) 0);
        file = null;
        edit = null;
        entry = null;
        caption = "";
        settle();
    }
}
