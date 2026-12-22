package org.messengpui.nativeapp;

import java.util.Arrays;

/**
 * What the media viewer hands to the one on the next screen when the phone turns: where it was, how the
 * video stood, and the one full file, so nothing is fetched again. It lives in memory only. No Android
 * classes, host-tested.
 */
final class ViewerKept {
    final String thread;
    final MediaAlbum album;
    /** The entry that was on screen. */
    final MediaAlbum.Item item;
    boolean bars = true, leaving;
    /** Where the video was, or -1 when there was none to go back to. */
    int position = -1;
    boolean playing;
    /** An animated picture that had been paused. */
    boolean paused;
    private NativeWebSession.Part part;
    private long session;
    private boolean loop;
    private byte[] data;

    ViewerKept(String thread, MediaAlbum album) {
        this.thread = thread;
        this.album = album;
        item = album.current();
    }

    /** Takes over the entry's file: the caller must no longer wipe it. */
    synchronized void carry(NativeWebSession.Part part, long session, byte[] data, boolean loop) {
        this.part = part;
        this.session = session;
        this.data = data;
        this.loop = loop;
    }

    NativeWebSession.Part part() { return part; }
    boolean loop() { return loop; }

    /** The file, once, for the same entry in the same session. Otherwise it stays to be wiped. */
    synchronized byte[] take(MediaAlbum.Item wanted, long current) {
        if (data == null || wanted != item || current != session) return null;
        byte[] taken = data;
        data = null;
        return taken;
    }

    synchronized void release() {
        if (data != null) Arrays.fill(data, (byte) 0);
        data = null;
    }
}
