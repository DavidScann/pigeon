package org.messengpui.nativeapp;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.util.Arrays;
import java.util.Comparator;
import java.util.function.Supplier;

/**
 * Worker-only copies of the pictures of listed stickers, so that a pack opened again shows and moves at once and
 * asks for nothing. A sticker's picture never changes. They are the public files of the packs, in the app's cache;
 * the oldest go first, and all of them at Log out.
 */
final class StickerFiles {
    static final long MOST_BYTES = 24L * 1024 * 1024;
    private static final int LARGEST = 1024 * 1024;
    private static final Object TRIMMING = new Object();

    private final File dir;
    private final long most;
    private long added;

    StickerFiles(File cache) { this(cache, MOST_BYTES); }

    StickerFiles(File cache, long most) {
        dir = cache == null ? null : new File(cache, "stickers");
        this.most = most;
    }

    /** The still or the moving picture of a sticker: the copy, else what {@code ask} gives, which is then kept. */
    byte[] get(long sticker, boolean moving, Supplier<byte[]> ask) {
        File file = dir == null || sticker <= 0 ? null : new File(dir, sticker + (moving ? ".moving" : ".still"));
        byte[] kept = file == null ? null : read(file);
        if (kept != null) return kept;
        byte[] found = ask.get();
        if (found != null && found.length > 0 && found.length <= LARGEST && file != null) keep(file, found);
        return found;
    }

    private static byte[] read(File file) {
        long length = file.length();
        if (length <= 0 || length > LARGEST) return null;
        byte[] data = new byte[(int) length];
        try (FileInputStream in = new FileInputStream(file)) {
            for (int at = 0; at < data.length;) {
                int n = in.read(data, at, data.length - at);
                if (n < 0) return null;
                at += n;
            }
        } catch (IOException gone) { return null; }
        file.setLastModified(System.currentTimeMillis());
        return data;
    }

    private void keep(File file, byte[] data) {
        if (!dir.isDirectory() && !dir.mkdirs()) return;
        // Written whole before it has its name, so that a half of one is never read.
        File part = null;
        try {
            part = File.createTempFile("new", ".part", dir);
            try (FileOutputStream out = new FileOutputStream(part)) { out.write(data); }
            if (part.renameTo(file)) part = null;
        } catch (IOException full) { /* It is asked for again next time. */ }
        finally { if (part != null) part.delete(); }
        synchronized (TRIMMING) {
            added += data.length;
            // The first one also counts what earlier screens left.
            if (added == data.length || added > most / 8) {
                added = 1;
                trim();
            }
        }
    }

    private void trim() {
        File[] files = dir.listFiles();
        if (files == null) return;
        long total = 0;
        for (File file : files) total += file.length();
        if (total <= most) return;
        Arrays.sort(files, Comparator.comparingLong(File::lastModified));
        for (File file : files) {
            if (total <= most * 3 / 4) return;
            total -= file.length();
            file.delete();
        }
    }

    static void clear(File cache) { clear(cache, "stickers"); }

    /** Erases one folder of the cache. The session keeps the pictures of chats in another one. */
    static void clear(File cache, String folder) {
        File dir = new File(cache, folder);
        File[] files = dir.listFiles();
        if (files != null) for (File file : files) file.delete();
        dir.delete();
    }
}
