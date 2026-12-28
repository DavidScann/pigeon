package org.messengpui.nativeapp;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.security.SecureRandom;

/**
 * One file being handed to another app. It has a fresh random address, lives in an app-private cache
 * directory, and is erased by the next one, after {@link #LIFETIME_MS}, at process start and at sign-out.
 * No Android classes, host-tested.
 */
final class ShareOut {
    static final String DIRECTORY = "share-out";
    /** A mail app may read only when the person presses send. An implementation choice. */
    static final long LIFETIME_MS = 30L * 60 * 1000;

    static final class Live {
        final String token, name, mime;
        final File file;
        final long until;

        private Live(String token, String name, String mime, File file, long until) {
            this.token = token;
            this.name = name;
            this.mime = mime;
            this.file = file;
            this.until = until;
        }
    }

    private Live live;

    /** Puts the whole file into the copy. */
    private interface Body {
        void writeTo(OutputStream out) throws IOException;
    }

    /** Replaces whatever was shared before. {@code data} stays the caller's. */
    synchronized Live publish(File directory, byte[] data, String name, String mime, long now) throws IOException {
        long length = data == null || data.length > AttachmentInput.LIMIT ? 0 : data.length;
        return publish(directory, length, out -> out.write(data), name, mime, now);
    }

    /** The same for an attachment of any size, copied in pieces. */
    synchronized Live publish(File directory, MediaData data, String name, String mime, long now)
            throws IOException {
        long length = data == null || data.length() > MediaFiles.LARGEST ? 0 : data.length();
        return publish(directory, length, data == null ? null : data::writeTo, name, mime, now);
    }

    private Live publish(File directory, long length, Body body, String name, String mime, long now)
            throws IOException {
        erase(directory);
        if (length == 0) throw new IOException("Invalid shared file");
        if (!directory.isDirectory() && !directory.mkdirs()) throw new IOException("No room for a shared file");
        if (length > AttachmentInput.LIMIT && directory.getUsableSpace() - MediaFiles.RESERVE < length)
            throw new IOException("No room for a shared file");
        byte[] random = new byte[16];
        new SecureRandom().nextBytes(random);
        StringBuilder token = new StringBuilder(32);
        for (byte b : random)
            token.append(Character.forDigit((b >> 4) & 15, 16)).append(Character.forDigit(b & 15, 16));
        // The file on disk carries no name from the chat.
        File file = new File(directory, token.toString());
        boolean written = false;
        try {
            try (OutputStream out = new FileOutputStream(file)) { body.writeTo(out); }
            written = true;
        } finally {
            if (!written) file.delete();
        }
        live = new Live(token.toString(), AttachmentExport.cleanName(name), mime, file, now + LIFETIME_MS);
        return live;
    }

    /** The live file only for its exact address; anything else, expired or erased included, is null. */
    synchronized Live resolve(String authority, String expectedAuthority, String scheme, String encodedPath,
            String query, String fragment, long now) {
        if (live == null || now >= live.until || !"content".equals(scheme) || !expectedAuthority.equals(authority)
                || query != null || fragment != null || !("/" + live.token).equals(encodedPath)) return null;
        return live;
    }

    synchronized Live live() { return live; }

    /** Forgets the address and deletes every file, leftovers of an earlier process included. */
    synchronized void erase(File directory) {
        live = null;
        File[] files = directory == null ? null : directory.listFiles();
        if (files != null) for (File file : files) file.delete();
        if (directory != null) directory.delete();
    }

    /** True while {@code token} is still the live one, for the timer that ends it. */
    synchronized boolean holds(String token) { return live != null && live.token.equals(token); }
}
