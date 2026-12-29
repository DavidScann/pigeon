package org.messengpui.nativeapp;

/**
 * JNI boundary for the background Meta web-session connection.
 *
 * <p>Status strings are content-free JSON: phase, counts, error codes and send states.
 * The separate local draft operation never touches the network or the status.
 */
final class NativeWebSession {
    static { System.loadLibrary("messenger_android"); }

    private NativeWebSession() {}

    /**
     * Starts the single background session; 0 means the stored record was rejected. {@code e2eeKey} is
     * the 32-byte data key for the encrypted-chat device state, or null to leave that client off. Rust
     * copies it; the caller zeroes its own array afterwards.
     */
    static native long startNative(byte[] storedRecord, String inboxPath, boolean allowSend, byte[] e2eeKey);

    /**
     * Asks the encrypted-chat client to register this device. True only for the first request made while
     * the status phase is {@code not_registered}. Call it from the explicit button and nowhere else.
     */
    static native boolean registerE2eeNative(long handle);

    /** Null message ID requests the conversation picture. Always call off the main thread. */
    static native byte[] mediaNative(long handle, String thread, String messageId);
    /** Session-local selection. The download address and server ID stay native. */
    static final class Part {
        final long token;
        final int kind;
        final String filename;

        Part(long token, int kind, String filename) {
            this.token = token;
            this.kind = kind;
            this.filename = filename;
        }
    }

    /** In memory only. Low six bits give the count, high bits identify the first preview. */
    static native long mediaStampNative(long handle, String thread, String messageId);
    /** A received voice note's stated length and bars, or null: four bytes of seconds, then the bars. */
    static native byte[] voiceNative(long handle, String thread, String messageId);
    /** Resolve and open on a worker. A replacement or withdrawal invalidates the token. */
    static native byte[] plainPreviewNative(long handle, String thread, String messageId, long token);
    /** Worker only. A card's preview picture, from Meta's CDN or encrypted media, never from the linked site. */
    static native byte[] cardPictureNative(long handle, String thread, String messageId);
    /** In memory only: the token and the kind of each attachment, one after the other. Kind 0 is the message's own. */
    static native long[] mediaPiecesNative(long handle, String thread, String messageId);
    static native Part[] mediaPartsNative(long handle, String thread, String messageId);
    static native byte[] mediaPartNative(long handle, String thread, String messageId, long token);
    /** Worker-only cache stamp for the current picture. No URL crosses into Java. */
    static native long avatarVersionNative(long handle, String thread);
    /** Read a recent sticker only if it is still a sticker in the original conversation. */
    static native byte[] stickerNative(long handle, String thread, String messageId);
    /** Worker-only descriptor lookup. A video can explicitly request silent GIF playback. */
    static native boolean gifNative(long handle, String thread, String messageId);
    /**
     * The JPEG preview embedded in a received encrypted attachment, or null. Reads only the saved
     * descriptor and makes no request. Plain threads have none.
     */
    static native byte[] thumbnailNative(long handle, String thread, String messageId);

    /**
     * One confirmed attachment on the checked route. {@code forwarded} is told to readers of an encrypted chat only. Encrypted GIFs use an MP4 with the GIF flag.
     * A plain upload sends the original bytes. {@code reply} is the message it answers, or null, and
     * {@code set} the pictures of an encrypted chat it is sent together with. A zero result means nothing was queued.
     */
    static native long sendMediaNative(long handle, int route, String thread, String name, String mime, byte[] bytes, boolean sticker,
            boolean gif, boolean voiceNote, int width, int height, byte[] thumbnail, String caption, boolean viewOnce,
            boolean forwarded, String reply, String set);

    /** One text with mentions; {@code target} is the message replied to, or null. */
    static native long sendMentionNative(long handle, int route, String thread, String target, String text,
            String[] ids, int[] spans);

    /** A text reply. The native worker checks the conversation and resolves the original author. */
    static native long replyNative(long handle, int route, String thread, String messageId, String text);

    /** Catalog hint only for a row already returned by a checked sticker lookup.
     * The worker revalidates it against SQLite before any submission. */
    static native long knownStickerNative(long handle, String source, String id);
    /** Check the original on a worker and pin the sticker ID through user confirmation. */
    static native long catalogStickerNative(long handle, String source, String id);
    static native long sendStickerNative(long handle, String thread, String source, String id, long expected, String reply);

    static native String statusNative(long handle);

    /**
     * Blocks until the session's status was written after {@code seen}, or the time is up, and returns the number
     * to ask with next. -1 once the session has stopped. Not for the main thread.
     */
    static native long awaitNewsNative(long handle, long seen, long timeoutMs);

    /**
     * The inbox ID of the message one send is saved as, or null while it has none. It is known before
     * the saved row can be read. Cheap, a lookup in memory.
     */
    static native String savedAsNative(long handle, long request);

    /**
     * The color the chat's participants chose for outgoing bubbles, as an opaque ARGB int, or 0 when the
     * server sent none. Read only; a theme change is never sent. Cheap, a lookup in memory.
     */
    static native int themeNative(long handle, String thread);
    /** Read-only, in-memory chat emoji from the current account's metadata. */
    static native String quickEmojiNative(long handle, String thread);

    /** Queues one text for a thread; 0 means refused (read-only session, invalid input or full queue). */
    static native long sendTextNative(long handle, long threadKey, String text);

    /** A fresh ID for a message that may have to be sent more than once, or 0. */
    static native long newSendIdNative();

    /** The next send queued from this thread goes out with this ID; 0 forgets one that was not used. */
    static native void nameNextSendNative(long id);

    /** {@link #sendTextNative} for a held quick reaction of size 1 to 3; 0 means refused. */
    static native long sendLargeEmojiNative(long handle, long threadKey, String emoji, int size);

    /**
     * Queues one text for an encrypted chat and returns its request number; 0 means refused and
     * nothing was queued (sending is off, the session is not connected, the thread is not an encrypted chat
     * we can write in, or the text is invalid or the queue is full). The request is sent at most once. Its outcome shows
     * up in the status JSON under {@code e2ee.sends}; see {@link NativeE2eeText#sendState}. There is no
     * way to ask for a repeat, and none must be built.
     */
    static native long sendE2eeTextNative(long handle, String threadId, String text, boolean forwarded);

    /**
     * {@link #sendE2eeTextNative} with the card of a link in the text. {@code reply} is the message it answers, or
     * null; {@code jpeg} is the card's picture, or null.
     */
    static native long sendE2eeLinkNative(long handle, String threadId, String reply, String text, String matched, String url,
            String title, String description, byte[] jpeg, int width, int height);

    /**
     * Passes a saved message of a plain chat on to another plain chat by its ID, on the terms of
     * {@link #sendTextNative}. Any other message ends as {@code unknown_message}, with nothing sent.
     */
    static native long forwardNative(long handle, String threadId, String messageId);

    /**
     * Queues where the person is for an encrypted chat, on the same terms as {@link #sendE2eeTextNative}.
     * Also 0 for a point out of range or at 0, 0. Only after the person confirmed it.
     */
    static native long sendE2eeLocationNative(long handle, String threadId, double latitude, double longitude, String reply);

    /**
     * Queues an encrypted one-to-one chat's disappearing setting, {@code seconds} long or 0 for off,
     * on the same terms as {@link #sendE2eeTextNative}. Only after the person confirmed it.
     */
    static native long sendE2eeTimerNative(long handle, String threadId, int seconds);

    /** Brings up a saved message of an encrypted chat again, on the same terms as {@link #sendE2eeTextNative}. */
    static native long bumpE2eeNative(long handle, String threadId, String messageId);

    /**
     * One reaction on the checked route. An empty emoji removes it. The worker verifies that
     * the target belongs to this thread. A zero return means nothing was queued.
     */
    static native long reactNative(long handle, int route, String threadId, String messageId, String emoji);

    /** Both workers require that the account sent the original text in this conversation. */
    static native long editNative(long handle, int route, String threadId, String messageId, String newText);

    /** Only after explicit confirmation. The worker checks the thread and author. */
    static native long unsendNative(long handle, int route, String threadId, String messageId);

    /** Read the saved route on the worker. 0 means that no removal is available. */
    static final int REMOVE_ACCOUNT = 1, REMOVE_DEVICE = 2;
    static native int removalKindNative(String inbox, String account, String thread);
    /** Plain chats only. Returns the pending send number or 0 if refused. */
    static native long removeNative(long handle, String thread, String message);
    /**
     * Encrypted chats only, both: they delete from the local inbox, off the main thread, and with
     * {@code tell} queue word of it to our own other devices. 0 when nothing was removed, -1 when
     * nobody is being told, else the pending send number.
     */
    static native long removeSealedNative(long handle, String inbox, String account, String thread, String message,
            boolean tell);
    static native long deleteSealedNative(long handle, String inbox, String account, String thread, boolean tell);
    /** 0 when the account has no other device, 1 when it has, -1 when that is not known. */
    static native int otherDevicesNative(long handle);
    /** Worker only. Whether an encrypted chat was deleted and nothing has come since. */
    static native boolean deletedChatNative(String inbox, String account, String thread);

    /** Switches sending on or off for the running session. Off refuses new requests and prevents dispatch of waiting plain sends. */
    static native void setAllowSendNative(long handle, boolean allowed);

    /** Separate opt-in for typing and encrypted read receipts. Both also require sending. */
    static native void setActivityNative(long handle, boolean on);

    /** Report an actually visible conversation head. Local read state is independent of sending. */
    static native void viewedNative(long handle, String thread, String messageId);
    /** Worker only. Save a local read while disconnected. Never queue a receipt for later. */
    static native boolean viewedLocallyNative(String inbox, String account, String thread, String messageId);

    /** Called on a worker after a list or notification action. */
    static void viewed(String inbox, String account, String thread, String messageId, MessengerSyncState.Snapshot now) {
        if (MessengerSyncState.signingOut || now.rejected() || !account.equals(now.account)) return;
        if (now.live() && now.handle != 0) viewedNative(now.handle, thread, messageId);
        else if (viewedLocallyNative(inbox, account, thread, messageId)) NativeInbox.Changes.publish(inbox, account);
    }

    /**
     * Who types in one chat now, from memory: null for nobody, the names used in that group (empty
     * where none is saved), or none at all for a one-to-one.
     */
    static native String[] typingNative(long handle, String thread);
    /** Sets or clears this device's unread mark: the chat's newest message ID, "" for none, or null. */
    static native String markUnreadNative(String inbox, String account, String thread, boolean unread);
    /** Pins or unpins one chat here at once, and asks the account where that may leave. */
    static native boolean pinChatNative(long handle, String inbox, String account, String thread, boolean pin);
    /** 1 when the chat is pinned, 0 when not, -1 when that cannot be read. */
    static native int chatPinnedNative(String inbox, String account, String thread);
    /** A refused pin (1) or unpin (2) not yet said, told once; 0 when there is none. */
    static native int chatPinRefusedNative(long handle);

    /** Blocking. */
    static boolean pinChat(String inbox, String account, String thread, boolean pin) {
        MessengerSyncState.Snapshot now = MessengerSyncState.get();
        long handle = account.equals(now.account) && !MessengerSyncState.signingOut ? now.handle : 0;
        if (!pinChatNative(handle, inbox, account, thread, pin)) return false;
        // The whole list is read again from the top, where the order changed.
        NativeInbox.Changes.publish(inbox, account);
        return true;
    }

    /**
     * "See when others are active", whether others may be asked about now, and the chats on screen.
     * Returns the version of what {@link #presenceSnapshotNative} reads, or -1 without a session.
     * Nothing about this account is ever told.
     */
    static native long presenceNative(long handle, boolean enabled, boolean mayAsk, String[] threads);
    /** Triples of id, active until (ms, 0 when not) and last active (ms, 0 when unknown). */
    static native String[] presenceSnapshotNative(long handle);

    /** Clears the mark of a chat just opened; true when it had one. */
    static native boolean openedNative(String inbox, String account, String thread);
    /** This chat's own read receipt switch, saved on this device. False when it could not be saved. */
    static native boolean setReceiptsOffNative(String inbox, String account, String thread, boolean off);
    /** 1 when this chat's receipts are off, 0 when on, -1 when that cannot be read. */
    static native int receiptsOffNative(String inbox, String account, String thread);

    /**
     * Blocking. Nothing about a mark is sent. Marking read then reports the newest message seen, as
     * opening the chat does, so the same switches decide what leaves.
     */
    static boolean markUnread(String inbox, String account, String thread, boolean unread) {
        String newest = markUnreadNative(inbox, account, thread, unread);
        if (newest == null) return false;
        MessengerSyncState.Snapshot now = MessengerSyncState.get();
        if (!unread && !newest.isEmpty()) viewed(inbox, account, thread, newest, now);
        NativeInbox.Changes.publish(inbox, account);
        return true;
    }

    /** The chats someone types in now, or null when there is none. */
    static native String[] typingThreadsNative(long handle);
    static native void composingNative(long handle, String thread, int route, boolean active);

    /** The thread cannot be sent into: groups we left, unknown threads, anything unreadable. */
    static final int SEND_READ_ONLY = 0;
    /** A plain thread, one-to-one or group: send with {@link #sendTextNative} and its numeric key. */
    static final int SEND_PLAIN = 1;
    /** An encrypted chat, with one other person or a group we are in: send with {@link #sendE2eeTextNative}. */
    static final int SEND_ENCRYPTED = 2;
    /** Nothing can be sent while the chat is in message requests, spam or a hidden folder. */
    static final int SEND_HELD_REQUEST = 3;
    static final int SEND_HELD_SPAM = 4;
    static final int SEND_HELD_HIDDEN = 5;
    /** A one-to-one chat with a person this account blocked. */
    static final int SEND_BLOCKED = 6;

    /** Memory-only session watch. Negative when unavailable. */
    static native long routeRevisionNative(long handle, String thread);

    /** Which of the {@code SEND_*} paths the thread can use. Reads the inbox; call off the main thread. */
    static native int sendKindNative(String inboxPath, String account, String threadId);

    /** Worker only. Null text loads. Empty text without a quote durably clears before submission.
     * Returns {body, reply ID, current excerpt} on load, an empty array on write, null on failure. */
    static native String[] draftNative(String directory, String account, byte[] key, int route,
            String thread, String text, String replyId, String mentions);
    /** Visible chat rows only. Never reads the quoted original or returns an unbounded body. */
    static native String draftPreviewNative(String directory, String account, byte[] key, int route, String thread);

    /** The ringing call with this token was answered here: it rings no more, and was not missed. */
    static native void joinedCallNative(long handle, String token);

    /** The person declined this call. Whoever carries the call of an encrypted chat tells that; for an ordinary group this does. */
    static native void declinedCallNative(long handle, String token);

    /**
     * Explicit sign-out of the encrypted-chat device. Removes it from the Messenger account when it is
     * registered and connected, stops the client and erases its local state. Blocks for up to about
     * {@code timeoutMs} plus a few seconds, so call it off the main thread. Result: 0 nothing to remove,
     * 1 removed, 2 not connected, 3 refused, 4 no answer; add 16 when the local state could not be erased.
     * See {@link NativeE2eeText#removal}. A failure here must never block the caller's own sign-out.
     */
    static native int signOutE2eeNative(long handle, long timeoutMs);

    static native void stopNative(long handle);
}
