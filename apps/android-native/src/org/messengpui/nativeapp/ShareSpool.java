package org.messengpui.nativeapp;

import java.io.DataInputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.security.GeneralSecurityException;
import java.security.SecureRandom;
import java.util.Arrays;
import java.util.Set;
import java.util.UUID;
import java.util.concurrent.ConcurrentHashMap;
import javax.crypto.Cipher;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.SecretKeySpec;

/**
 * Holds several shared files on disk, so only the one being sent is in memory. The other app's permission to
 * read them ends with the screen, before the last one may have left. The key exists only in this object: what a
 * killed process leaves behind cannot be read, and the next share removes it. One thread, no Android types.
 */
final class ShareSpool implements AutoCloseable {
    private static final Set<String> OPEN = ConcurrentHashMap.newKeySet();
    private static final int TAG = 16;
    private static final int IV = 12;

    private final File directory;
    private final byte[] key = new byte[32];
    private int count;
    private boolean closed;

    ShareSpool(File root) throws IOException {
        String name = UUID.randomUUID().toString();
        new SecureRandom().nextBytes(key);
        OPEN.add(name);
        File[] old = root.listFiles();
        if (old != null) for (File left : old) if (!OPEN.contains(left.getName())) erase(left);
        directory = new File(root, name);
        if (!directory.mkdirs()) { OPEN.remove(name); throw new IOException("No room for shared files"); }
    }

    int count() { return count; }

    /** Adds one file. {@code raw} stays the caller's. */
    void add(byte[] raw) throws IOException {
        if (closed || count >= ShareInput.MAX_FILES || raw.length == 0 || raw.length > AttachmentInput.LIMIT)
            throw new IOException("Invalid shared file");
        File target = file(count);
        boolean saved = false;
        try {
            // A failed write may be followed by another file in the same position.
            // Give every attempt a fresh IV and authenticate its position separately.
            byte[] iv = new byte[IV];
            new SecureRandom().nextBytes(iv);
            Cipher cipher = cipher(Cipher.ENCRYPT_MODE, iv, count);
            try (OutputStream out = new FileOutputStream(target)) {
                out.write(iv);
                out.write(cipher.doFinal(raw));
            }
            saved = true;
        } catch (GeneralSecurityException failed) {
            throw new IOException(failed);
        } finally {
            if (!saved) target.delete();
        }
        count++;
    }

    byte[] read(int index) throws IOException {
        if (closed || index < 0 || index >= count) throw new IOException("Closed");
        File file = file(index);
        long length = file.length();
        if (length <= IV + TAG || length > AttachmentInput.LIMIT + IV + TAG) throw new IOException("Changed");
        byte[] iv = new byte[IV], sealed = new byte[(int) length - IV];
        try (DataInputStream in = new DataInputStream(new FileInputStream(file))) {
            in.readFully(iv);
            in.readFully(sealed);
            if (in.read() != -1) throw new IOException("Changed");
            return cipher(Cipher.DECRYPT_MODE, iv, index).doFinal(sealed);
        } catch (GeneralSecurityException changed) {
            throw new IOException(changed);
        }
    }

    private File file(int index) { return new File(directory, Integer.toString(index)); }

    private Cipher cipher(int mode, byte[] iv, int index) throws GeneralSecurityException {
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(mode, new SecretKeySpec(key, "AES"),
                new GCMParameterSpec(TAG * 8, iv));
        cipher.updateAAD(ByteBuffer.allocate(4).putInt(index).array());
        return cipher;
    }

    @Override public void close() {
        if (closed) return;
        closed = true;
        Arrays.fill(key, (byte) 0);
        erase(directory);
        OPEN.remove(directory.getName());
    }

    private static void erase(File directory) {
        File[] files = directory.listFiles();
        if (files != null) for (File file : files) file.delete();
        directory.delete();
    }
}
