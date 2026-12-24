package org.messengpui.nativeapp;

/**
 * What the media viewer hands to the one on the next screen when the phone turns: where it was, how the
 * video stood, and the one full file, so nothing is fetched again. It lives in memory only. No Android
 * classes, host-tested.
 */
final class ViewerKept {
    /** The screen the viewer was opened over, which comes back under it. */
    enum Origin { CHAT, SHARED_MEDIA }

    final String thread;
    final MediaAlbum album;
    /** The entry that was on screen. */
    final MediaAlbum.Item item;
    boolean bars = true, leaving;
    Origin origin = Origin.CHAT;
    /** The entry had been asked for, so a large one may still load on a metered network. */
    boolean asked = true;
    /** Where the video was, or -1 when there was none to go back to. */
    int position = -1;
    boolean playing;
    /** An animated picture that had been paused. */
    boolean paused;
    private NativeWebSession.Part part;
    private long session;
    private boolean loop;
    private MediaData data;

    ViewerKept(String thread, MediaAlbum album) {
        this.thread = thread;
        this.album = album;
        item = album.current();
    }

    /** Takes over the entry's file: the caller must no longer let go of it. */
    synchronized void carry(NativeWebSession.Part part, long session, MediaData data, boolean loop) {
        this.part = part;
        this.session = session;
        this.data = data;
        this.loop = loop;
    }

    /** Whether it has to wait for the details screen that is still being made under the shared media screen. */
    boolean waits(boolean detailsComing) { return origin == Origin.SHARED_MEDIA && detailsComing; }

    NativeWebSession.Part part() { return part; }
    boolean loop() { return loop; }

    /** The file, once, for the same entry in the same session. Otherwise it stays to be let go. */
    synchronized MediaData take(MediaAlbum.Item wanted, long current) {
        if (data == null || wanted != item || current != session) return null;
        MediaData taken = data;
        data = null;
        return taken;
    }

    synchronized void release() {
        if (data != null) data.release();
        data = null;
    }
}
