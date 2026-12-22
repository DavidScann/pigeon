package org.messengpui.nativeapp;

import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.util.Arrays;
import java.util.Comparator;

/** Worker-only, best-effort profile image cache. Serialize publications with
 * sign-out so a delayed image cannot recreate the account's files. */
final class AvatarDisk {
    static final int MAX_FILES = 256;
    static final long MAX_BYTES = 8L * 1024 * 1024;
    static final int MAX_IMAGE_BYTES = 256 * 1024;
    private static final int MAGIC = 0x4d504901; // profile cache, version 1
    private static final int HEADER_BYTES = 16;
    private static final Object LOCK = new Object();
    private static volatile long generation;

    private final long opened = generation;
    private final File dir;
    private static volatile long written;
    private long inventoried = -1;
    private long bytes;
    private int count;

    static final class Entry {
        final byte[] jpeg;
        final long saved;
        Entry(byte[] jpeg, long saved) { this.jpeg = jpeg; this.saved = saved; }
    }

    AvatarDisk(File root, String account) {
        dir = root == null ? null : new File(root, ChatMedia.avatarDirectory(account));
    }

    boolean current() { return generation == opened; }

    static void clear(File root, String account) {
        synchronized (LOCK) {
            ++generation;
            if (root == null) return;
            File directory = new File(root, ChatMedia.avatarDirectory(account));
            File[] files = directory.listFiles();
            if (files != null) for (File file : files) file.delete();
            directory.delete();
        }
    }

    Entry read(String thread, long version) {
        if (dir == null || version <= 0) return null;
        File file = new File(dir, ChatMedia.avatarKey(thread));
        synchronized (LOCK) {
            if (!current() || !file.isFile()) return null;
            try (DataInputStream in = new DataInputStream(new FileInputStream(file))) {
                if (in.readInt() != MAGIC || in.readLong() != version) return null;
                int length = in.readInt();
                if (length <= 0 || length > MAX_IMAGE_BYTES || file.length() != length + HEADER_BYTES) return null;
                byte[] jpeg = new byte[length];
                in.readFully(jpeg);
                return new Entry(jpeg, file.lastModified());
            } catch (IOException ignored) { return null; }
        }
    }

    /** Clear a retired version only. No old callback can erase a newer file. */
    void forget(String thread, long version) {
        if (dir == null || version <= 0) return;
        File file = new File(dir,ChatMedia.avatarKey(thread));
        synchronized (LOCK) {
            if (!current() || !file.isFile()) return;
            try (DataInputStream in = new DataInputStream(new FileInputStream(file))) {
                if (in.readInt()!=MAGIC || in.readLong()!=version) return;
            } catch (IOException missing) { return; }
            if (file.delete()) ++written;
        }
    }

    boolean write(String thread, long version, byte[] jpeg) {
        if (dir == null || version <= 0 || jpeg == null || jpeg.length == 0 || jpeg.length > MAX_IMAGE_BYTES) return false;
        File file = new File(dir, ChatMedia.avatarKey(thread));
        synchronized (LOCK) {
            if (!current() || !dir.isDirectory() && !dir.mkdirs()) return false;
            File temporary = null;
            try {
                boolean replacing = file.isFile();
                long previous = replacing ? file.length() : 0;
                temporary = File.createTempFile("avatar-", ".tmp", dir);
                try (DataOutputStream out = new DataOutputStream(new FileOutputStream(temporary))) {
                    out.writeInt(MAGIC);
                    out.writeLong(version);
                    out.writeInt(jpeg.length);
                    out.write(jpeg);
                }
                if (!temporary.renameTo(file)) return false;
                temporary = null;
                bytes += jpeg.length + HEADER_BYTES - previous;
                if (!replacing) count++;
                boolean changedElsewhere = inventoried != written;
                inventoried = ++written;
                if (changedElsewhere || count > MAX_FILES || bytes > MAX_BYTES) trim(file);
                return true;
            } catch (IOException ignored) { return false; }
            finally { if (temporary != null) temporary.delete(); }
        }
    }

    // Run on first publication and at the cap. Trim in batches to avoid a
    // directory walk for every new item in a long scroll. Dates are write
    // times, not access times, so a hit cannot silently extend freshness.
    private void trim(File keep) {
        File[] inventory = dir.listFiles();
        if (inventory == null) { inventoried = -1; return; }
        bytes = 0;
        count = inventory.length;
        for (File file : inventory) bytes += file.length();
        if (count > MAX_FILES || bytes > MAX_BYTES) {
            Arrays.sort(inventory, Comparator.comparingLong(File::lastModified));
            for (File file : inventory) {
                if (count <= MAX_FILES * 7 / 8 && bytes <= MAX_BYTES * 7 / 8) break;
                if (keep.equals(file)) continue;
                long size = file.length();
                if (file.delete()) { bytes -= size; count--; }
            }
        }
    }
}
