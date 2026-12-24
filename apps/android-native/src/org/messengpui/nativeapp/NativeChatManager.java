package org.messengpui.nativeapp;

/** Chat management on the running web session. See {@code ChatManager}. */
final class NativeChatManager {
    static {
        System.loadLibrary("messenger_android");
    }

    private NativeChatManager() {}

    /**
     * The saved chat, or null: encrypted ("0"/"1"), kind, member, listed, name, account mute, folder
     * ("0" inbox, "1" requests, "2" spam, "3" archived, "4" hidden), the other person of a one-to-one or
     * empty, blocked ("0"/"1"), then an ID and a name for each member. Reads the inbox: call off the main
     * thread.
     */
    static native String[] infoNative(String inboxPath, String account, String thread);

    /** Whether an encrypted chat would take a pin or unpin of this message now. Reads the inbox. */
    static native boolean sealedPinNative(String inboxPath, String account, String thread, String message);

    /** Whether the account-wide mute applies now. Reads the inbox. */
    static native boolean mutedNative(String inboxPath, String account, String thread);

    /** A request number, or 0 when nothing was queued. Reads the inbox: call off the main thread. */
    static native long requestNative(long handle, int action, String thread, String name, String[] ids,
            long muteUntil);

    /** Upload a JPEG as a group's photo. Like {@code requestNative}: off the main thread. */
    static native long photoNative(long handle, String thread, byte[] jpeg);

    /**
     * The themes a chooser may offer, as pairs of theme ID and ARGB color, the default first; or null.
     * Reads the inbox: call off the main thread.
     */
    static native String[] themesNative(String inboxPath, String account);

    /** "queued", "sent", "done", "failed", "unknown" or "absent". */
    static native String stateNative(long handle, long request);

    /** The new group's chat ID, or null. */
    static native String createdNative(long handle, long request);

    /** ID and name pairs of the people the saved rows say the account blocked, or null when unreadable. */
    static native String[] blockedNative(String inboxPath, String account);

    /**
     * ID, name and one-to-one chat (the last two may be empty) of each person restricted and not
     * also blocked, or null when unreadable.
     */
    static native String[] restrictedNative(String inboxPath, String account);

    /** ID and name pairs of the named people saved here, by name, or null when unreadable. */
    static native String[] savedPeopleNative(String inboxPath, String account);

    /** The account's own saved username, empty when none, or null when unreadable. */
    static native String ownUsernameNative(String inboxPath, String account);
}
