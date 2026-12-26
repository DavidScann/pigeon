package org.messengpui.nativeapp;

/** Notes and stories. Each is one request or one download and waits for it: call them on a worker. */
final class NativeStories {
    static { System.loadLibrary("messenger_android"); }

    private NativeStories() {}

    /** Lines of ID, name, whether something is up and whether it was seen. Null when it could not be read. */
    static native String[] trayNative(long handle);
    /** The cards of up to five people of the tray, their IDs with commas between. Marks nothing as seen. */
    static native String[] cardsNative(long handle, String people);
    /** The photo or video of a listed story, or the still of a video. */
    static native byte[] fileNative(long handle, String story, boolean still);
    static native byte[] faceNative(long handle, String person);
    /** The account itself in one such line, or null. */
    static native String[] ownNative(long handle);
    /** Tells the owner that this one was opened. False when nothing was told, as with receipts off. */
    static native boolean seenNative(long handle, String story);

    /**
     * What a change came to. All of these need "Allow sending", ask once and never again, and leave an unknown
     * one to the person.
     */
    static final int DONE = 0, NOT_DONE = 1, UNKNOWN = 2;

    /** Reacts to a story with one of {@link Stories#REACTIONS}. */
    static native int reactNative(long handle, String story, String emoji);
    /** Answers a note or story in the chat with its owner, with a small picture of it or null. Waits until it is sent. */
    static native int replyNative(long handle, String story, String thread, String text, byte[] jpeg, int width, int height);
    /** Whom a new note goes to by itself: CONTACTS, FRIENDS, PUBLIC or CUSTOM, or null. */
    static native String noteAudienceNative(long handle);
    /** Whom the account's stories go to: a name and what it means, or null. */
    static native String[] audienceNative(long handle);
    /** {@code song} is the number of a listed song or null, {@code from} where in it the note starts, in milliseconds. */
    static native int newNoteNative(long handle, String text, String audience, String song, int from);
    /**
     * Songs for a note, or without a search the suggested ones, a line each: number, length in milliseconds, what
     * it is listed under, title, artist. Null when they could not be read.
     */
    static native String[] songsNative(long handle, String search);
    /** Where the best parts of the listed songs start, a song a line: number, then milliseconds, the best first. */
    static native String[] highlightsNative(long handle, String search);
    static native byte[] coverNative(long handle, String song);
    /** A piece of a listed song, of the song of a listed note or of the video of a listed story, as {@link MediaPieces.Source} has it. */
    static native byte[] pieceNative(long handle, String id, boolean song, int index);
    /** Uploads a photo and puts it in the account's story. */
    static native int newPhotoNative(long handle, byte[] jpeg);
    /** Deletes a note or story of the account's own. */
    static native int deleteNative(long handle, String story);
}
