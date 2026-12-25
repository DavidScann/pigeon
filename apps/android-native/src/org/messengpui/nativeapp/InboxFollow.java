package org.messengpui.nativeapp;

/** Tells an open chat screen what the sync wrote: it writes without going through Java. Main thread. */
final class InboxFollow {
    private String signature = "";
    private long appearance, directory, handle, history;
    private boolean online, sealed;

    /** As a screen is built: its first read already holds what was written up to here. */
    void from(MessengerSyncState.Snapshot snapshot) {
        signature = snapshot.inboxSignature;
        appearance = snapshot.appearance;
        directory = snapshot.directory;
        handle = snapshot.handle;
        history = snapshot.history;
        online = sealed = false;
    }

    void follow(MessengerSyncState.Snapshot snapshot, NativeInboxView view, String path, String account) {
        // A send in flight is answered through the status; look every poll, it costs one small JSON read.
        view.refreshSend();
        boolean reconnect = handle != snapshot.handle;
        if (reconnect || directory != snapshot.directory) {
            directory = snapshot.directory;
            view.refreshHeading();
        }
        if (reconnect || appearance != snapshot.appearance) {
            appearance = snapshot.appearance;
            handle = snapshot.handle;
            view.refreshAppearance();
        }
        if (reconnect || !snapshot.inboxSignature.equals(signature)) {
            signature = snapshot.inboxSignature;
            NativeInbox.Changes.publish(path, account);
        }
        // After publishing, so that one read covers both the new rows and the longer list.
        boolean connected = snapshot.canSend(NativeSendFlow.Kind.PLAIN);
        boolean again = reconnect || connected && !online;
        if (again || history != snapshot.history) view.refreshOlder(again);
        history = snapshot.history;
        online = connected;
        boolean encrypted = snapshot.canSend(NativeSendFlow.Kind.ENCRYPTED);
        if (encrypted && (reconnect || !sealed)) view.refreshPictures();
        sealed = encrypted;
    }
}
