package org.messengpui.nativeapp;

import java.io.File;
import java.util.concurrent.Executor;
import java.util.function.Consumer;
import org.messengpui.nativeapp.NativeSendFlow.Kind;

/**
 * Connects the send bar to the running web session: the saved switch, the one JNI call (plain or encrypted, by the thread's kind) that queues a
 * send, and the content-free status the sync service already mirrors into {@link MessengerSyncState}.
 *
 * <p>Each call makes one native call, and {@link #outcome} only reads. What waits and goes again is up to
 * {@link NativeSendFlow}, and only for a {@link #keeping} one.
 */
final class NativeSessionSender implements NativeSendFlow.Sender {
    private final NativeSendSetting.Store store;
    private final String account, inboxPath;
    private final Executor worker, main;
    private final NativeSendFlow.Tracking tracked;
    /** For the chats on screen, whose messages wait for a connection: told when what waits may have changed. */
    private java.util.function.Consumer<NativeSendFlow.Tracking> kept;

    NativeSessionSender keeping(java.util.function.Consumer<NativeSendFlow.Tracking> kept) {
        this.kept = kept;
        return this;
    }

    @Override public boolean keeps() {
        return kept != null && !MessengerSyncState.signingOut && NativeSendSetting.allowed(store, account);
    }

    @Override public long newId() {
        try { return NativeWebSession.newSendIdNative(); }
        catch (RuntimeException | LinkageError unavailable) { return 0; }
    }

    @Override public void name(long id) {
        if (kept != null) NativeWebSession.nameNextSendNative(id);
    }

    @Override public void kept(NativeSendFlow.Tracking tracking) { kept.accept(tracking); }

    @Override public NativeSendFlow.Tracking tracking() { return tracked; }

    /**
     * @param worker runs the inbox read behind {@link #checkThread}
     * @param main runs the answer on the main thread
     */
    NativeSessionSender(NativeSendSetting.Store store, String account, File inbox, Executor worker, Executor main,
            NativeSendFlow.Tracking tracked) {
        this.tracked = tracked;
        this.store = store;
        this.account = account;
        this.inboxPath = inbox.getAbsolutePath();
        this.worker = worker;
        this.main = main;
    }

    @Override public boolean allowed() {
        return allowed(MessengerSyncState.get());
    }

    @Override public long connection() {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        return allowed(snapshot) ? snapshot.handle : 0;
    }

    @Override public long routeRevision(String thread) {
        long handle = connection();
        if (handle == 0 || thread == null) return -1;
        try { return NativeWebSession.routeRevisionNative(handle, thread); }
        catch (RuntimeException | LinkageError unavailable) { return -1; }
    }
    @Override public boolean online(Kind kind) { return MessengerSyncState.get().canSend(kind); }

    private boolean allowed(MessengerSyncState.Snapshot snapshot) {
        return account.equals(snapshot.account) && NativeSendSetting.allowed(store, account)
                && snapshot.phase == MessengerSyncState.Phase.RUNNING
                && snapshot.handle != 0 && !MessengerSyncState.signingOut;
    }

    @Override public void checkThread(final String threadId, final Consumer<Kind> done) {
        try {
            worker.execute(() -> {
                int kind;
                try { kind = NativeWebSession.sendKindNative(inboxPath, account, threadId); }
                catch (RuntimeException | UnsatisfiedLinkError e) { kind = NativeWebSession.SEND_READ_ONLY; }
                final Kind answer = kind(kind);
                try {
                    main.execute(() -> done.accept(answer));
                } catch (RuntimeException ignored) { }
            });
        } catch (RuntimeException e) {
            // A worker that is shutting down: the screen is closing, so no bar.
        }
    }

    @Override public long send(String threadId, Kind kind, String text) { return send(threadId, kind, text, false); }

    @Override public long sendForwarded(String thread, Kind kind, String text) { return send(thread, kind, text, true); }

    @Override public long forward(String thread, String messageId) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (!allowed(snapshot) || !snapshot.canSend(Kind.PLAIN)) return 0;
        long request = NativeWebSession.forwardNative(snapshot.handle, thread, messageId);
        sent(snapshot, request);
        return request;
    }

    private long send(String threadId, Kind kind, String text, boolean forwarded) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (!allowed(snapshot) || !snapshot.canSend(kind)) return 0;
        long request;
        if (kind == Kind.ENCRYPTED) {
            request = NativeWebSession.sendE2eeTextNative(snapshot.handle, threadId, text, forwarded);
        } else if (kind == Kind.PLAIN) {
            long key;
            try { key = Long.parseLong(threadId); } catch (NumberFormatException e) { return 0; }
            if (key <= 0) return 0;
            request = NativeWebSession.sendTextNative(snapshot.handle, key, text);
        } else {
            return 0;
        }
        sent(snapshot, request);
        return request;
    }

    @Override public long large(String thread, Kind kind, String emoji, int size) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (kind != Kind.PLAIN || !allowed(snapshot) || !snapshot.canSend(kind)) return 0;
        long key;
        try { key = Long.parseLong(thread); } catch (NumberFormatException e) { return 0; }
        if (key <= 0) return 0;
        long request = NativeWebSession.sendLargeEmojiNative(snapshot.handle, key, emoji, size);
        sent(snapshot, request);
        return request;
    }

    /** Queued by {@code snapshot}'s session, whose answer is looked for at once. */
    private void sent(MessengerSyncState.Snapshot snapshot, long request) {
        if (request == 0) return;
        tracked.sentOn = snapshot.handle;
        MessengerSyncState.nudge();
    }

    static Kind kind(int route) {
        switch (route) {
            case NativeWebSession.SEND_PLAIN: return Kind.PLAIN;
            case NativeWebSession.SEND_ENCRYPTED: return Kind.ENCRYPTED;
            case NativeWebSession.SEND_HELD_REQUEST: return Kind.REQUEST;
            case NativeWebSession.SEND_HELD_SPAM: return Kind.SPAM;
            case NativeWebSession.SEND_HELD_HIDDEN: return Kind.HIDDEN;
            case NativeWebSession.SEND_BLOCKED: return Kind.BLOCKED;
            default: return Kind.READ_ONLY;
        }
    }

    private static int route(Kind kind) {
        return kind == Kind.ENCRYPTED ? NativeWebSession.SEND_ENCRYPTED
                : kind == Kind.PLAIN ? NativeWebSession.SEND_PLAIN : NativeWebSession.SEND_READ_ONLY;
    }

    @Override public void typing(String thread, Kind kind, boolean active) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (route(kind) != 0 && allowed(snapshot) && snapshot.canSend(kind) && NativeSendSetting.sharesActivity(store, account)) {
            NativeWebSession.composingNative(snapshot.handle, thread, route(kind), active);
        }
    }

    @Override public long reply(String thread, Kind kind, String messageId, String text) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (!allowed(snapshot) || !snapshot.canSend(kind) || route(kind) == 0) return 0;
        long request = NativeWebSession.replyNative(snapshot.handle, route(kind), thread, messageId, text);
        sent(snapshot, request);
        return request;
    }

    @Override public long linked(String thread, Kind kind, String target, String text, LinkDraft.Card card) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (kind != Kind.ENCRYPTED || !allowed(snapshot) || !snapshot.canSend(kind)) return 0;
        long request = NativeWebSession.sendE2eeLinkNative(snapshot.handle, thread, target, text, card.matched, card.url, card.title,
                card.description, card.jpeg, card.width, card.height);
        sent(snapshot, request);
        return request;
    }

    @Override public long mention(String thread, Kind kind, String target, String text, String[] ids, int[] spans) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (!allowed(snapshot) || !snapshot.canSend(kind) || route(kind) == 0) return 0;
        long request = NativeWebSession.sendMentionNative(snapshot.handle, route(kind), thread, target, text, ids, spans);
        sent(snapshot, request);
        return request;
    }

    @Override public long sticker(String thread, String source, String id, long expected, String reply) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (!allowed(snapshot) || !snapshot.canSend(Kind.PLAIN)) return 0;
        long request = NativeWebSession.sendStickerNative(snapshot.handle, thread, source, id, expected, reply);
        sent(snapshot, request);
        return request;
    }

    @Override public long listedSticker(String thread, long sticker, String reply) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (!allowed(snapshot) || !snapshot.canSend(Kind.PLAIN)) return 0;
        long request = NativeCatalog.sendStickerNative(snapshot.handle, thread, sticker, reply);
        sent(snapshot, request);
        return request;
    }

    @Override public long sendFile(String thread, Kind kind, NativeSendFlow.File file) {
        return sendFile(thread, kind, file, false);
    }

    @Override public long sendFileForwarded(String thread, Kind kind, NativeSendFlow.File file) {
        return sendFile(thread, kind, file, true);
    }

    private long sendFile(String thread, Kind kind, NativeSendFlow.File file, boolean forwarded) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (!allowed(snapshot) || !snapshot.canSend(kind) || route(kind) == 0) return 0;
        long request = file.large != null
                ? NativeMedia.send(snapshot.handle, route(kind), thread, file,
                        MediaFiles.in(new File(inboxPath).getParentFile()), forwarded)
                : NativeWebSession.sendMediaNative(snapshot.handle, route(kind), thread, file.name, file.mime, file.bytes,
                        file.sticker, file.gif, file.voiceNote, file.width, file.height, file.thumbnail, file.caption,
                        file.once, forwarded, file.reply, file.set);
        sent(snapshot, request);
        return request;
    }

    @Override public long location(String thread, double latitude, double longitude, String reply) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (!allowed(snapshot) || !snapshot.canSend(Kind.ENCRYPTED)) return 0;
        long request = NativeWebSession.sendE2eeLocationNative(snapshot.handle, thread, latitude, longitude, reply);
        sent(snapshot, request);
        return request;
    }

    @Override public long bump(String thread, String messageId) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (!allowed(snapshot) || !snapshot.canSend(Kind.ENCRYPTED)) return 0;
        long request = NativeWebSession.bumpE2eeNative(snapshot.handle, thread, messageId);
        sent(snapshot, request);
        return request;
    }

    @Override public long[] progress(long request) { return NativeMedia.uploadProgress(tracked.sentOn, request); }

    @Override public long react(String thread, Kind kind, String messageId, String emoji) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (!allowed(snapshot) || !snapshot.canSend(kind) || route(kind) == 0) return 0;
        long request = NativeWebSession.reactNative(snapshot.handle, route(kind), thread, messageId, emoji);
        sent(snapshot, request);
        return request;
    }

    @Override public long edit(String thread, Kind kind, String messageId, String newText) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (!allowed(snapshot) || !snapshot.canSend(kind) || route(kind) == 0) return 0;
        long request = NativeWebSession.editNative(snapshot.handle, route(kind), thread, messageId, newText);
        sent(snapshot, request);
        return request;
    }

    @Override public long unsend(String thread, Kind kind, String messageId) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (!allowed(snapshot) || !snapshot.canSend(kind) || route(kind) == 0) return 0;
        long request = NativeWebSession.unsendNative(snapshot.handle, route(kind), thread, messageId);
        sent(snapshot, request);
        return request;
    }

    @Override public String savedAs(long session, long request) {
        try { return NativeWebSession.savedAsNative(session, request); }
        catch (RuntimeException | LinkageError unavailable) { return null; }
    }

    @Override public NativeSendFlow.Outcome outcome(long request) {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        if (snapshot.status == null || snapshot.handle != tracked.sentOn || !account.equals(snapshot.account)
                || MessengerSyncState.signingOut) return null;
        return find(snapshot.status, request);
    }

    @Override public boolean live() {
        MessengerSyncState.Snapshot snapshot = MessengerSyncState.get();
        return snapshot.phase == MessengerSyncState.Phase.RUNNING && snapshot.handle != 0 && snapshot.handle == tracked.sentOn
                && account.equals(snapshot.account) && !MessengerSyncState.signingOut;
    }

    @Override public boolean left() {
        String open = MessengerSyncState.get().account;
        return open != null && !open.equals(account);
    }

    /** Reads one request's state out of a status JSON; null when the status does not list it (yet). */
    static NativeSendFlow.Outcome find(String statusJson, long request) { return NativeSendStatus.find(statusJson, request); }
}
