package org.messengpui.nativeapp;

import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Arrays;
import java.util.LinkedHashSet;
import java.util.concurrent.Executor;
import java.util.concurrent.RejectedExecutionException;

/**
 * Saves received photos to the gallery while the "Save photos" switch is on. It fetches nothing: it is offered
 * the pictures the app has loaded anyway. No Android types, so a host test drives it; {@link SavePhotos} holds
 * what touches the phone.
 *
 * <p>Every doubt means not saving: one's own pictures, anything but a still image, a picture from before the
 * switch was turned on, a disappearing one (the inbox says, see {@code savableNative}), and anything while app
 * lock hides the app. A view-once picture is never loaded, so it is never offered.
 */
final class PhotoSaver {
    /** Most saved pictures remembered, so that each is saved once. */
    static final int REMEMBERED = 4000;

    /** The phone's side. */
    interface Phone {
        /** When the switch was turned on, or -1 while it is off. Any thread. */
        long since();
        /** Whether app lock hides the app now, or the account is being signed out. Main thread. */
        boolean hidden();
        /** Whether the inbox allows it. A worker. */
        boolean savable(String thread, String messageId, long since);
        /** A new gallery entry. A worker. */
        boolean save(byte[] data, String name, String mime);
        /** What was saved before, one key to a line, and keeps it. A worker. */
        String saved();
        void saved(String lines);
    }

    private final Phone phone;
    private final String account;
    private final Executor worker, main;

    /** {@code worker} is one thread: that is what saves each picture once. */
    PhotoSaver(Phone phone, String account, Executor worker, Executor main) {
        this.phone = phone;
        this.account = account;
        this.worker = worker;
        this.main = main;
    }

    /** Whether this row's picture is worth a closer look: a received image, with the switch on. */
    static boolean wanted(long since, String account, NativeInbox.Message row) {
        return since >= 0 && row != null && row.kind == NativeInbox.KIND_IMAGE && !row.unsent
                && !account.equals(row.senderId)
                // A server list names no sender, so it may be your own.
                && !row.unsaved;
    }

    static boolean still(String mime) {
        return "image/jpeg".equals(mime) || "image/png".equals(mime) || "image/webp".equals(mime);
    }

    /** A picture was loaded. Any thread; {@code data} stays the caller's. */
    void offer(NativeInbox.Message row, byte[] data) {
        long since = phone.since();
        if (data == null || data.length == 0 || !wanted(since, account, row)) return;
        AttachmentExport kind = AttachmentExport.suggest(row.kind, "", data, false);
        if (!still(kind.mime)) return;
        byte[] copy = data.clone();
        String thread = row.threadId, id = row.id;
        Runnable drop = () -> Arrays.fill(copy, (byte) 0);
        try {
            worker.execute(() -> {
                if (!phone.savable(thread, id, since)) {
                    drop.run();
                    return;
                }
                main.execute(() -> {
                    if (phone.hidden()) {
                        drop.run();
                        return;
                    }
                    try { worker.execute(() -> { try { write(thread, id, copy, kind, since); } finally { drop.run(); } }); }
                    catch (RejectedExecutionException busy) { drop.run(); }
                });
            });
        } catch (RejectedExecutionException busy) {
            // Offered again the next time it is loaded.
            drop.run();
        }
    }

    private void write(String thread, String id, byte[] data, AttachmentExport kind, long since) {
        // Turned off, or off and on again, since this was offered.
        if (phone.since() != since) return;
        String key = key(thread, id, data);
        LinkedHashSet<String> saved = new LinkedHashSet<>();
        for (String line : phone.saved().split("\n")) if (!line.isEmpty()) saved.add(line);
        if (saved.contains(key)) return;
        if (!phone.save(data, kind.galleryName(System.currentTimeMillis(), java.util.TimeZone.getDefault()),
                kind.mime)) return;
        saved.add(key);
        java.util.Iterator<String> oldest = saved.iterator();
        while (saved.size() > REMEMBERED) {
            oldest.next();
            oldest.remove();
        }
        phone.saved(String.join("\n", saved));
    }

    /** One picture of one message, without saying which. */
    static String key(String thread, String id, byte[] data) {
        try {
            MessageDigest digest = MessageDigest.getInstance("SHA-256");
            digest.update((thread + "\0" + id + "\0").getBytes(java.nio.charset.StandardCharsets.UTF_8));
            StringBuilder hex = new StringBuilder();
            for (byte b : digest.digest(data)) hex.append(String.format(java.util.Locale.ROOT, "%02x", b));
            return hex.toString();
        } catch (NoSuchAlgorithmException impossible) {
            throw new AssertionError(impossible);
        }
    }
}
