package org.messengpui.nativeapp;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.Arrays;
import java.util.function.Supplier;

/**
 * The background pictures of themes, as downloaded, kept in the app's cache so that a chat draws them
 * offline. At most {@link #KEPT} of them; the ones unused for longest go first. No Android here, so that a
 * host test can drive it.
 *
 * <p>These are Messenger's own stock pictures, not anything a person sent.
 */
final class ThemeArt {
    static final int KEPT = 6;
    static final int LARGEST = 8 * 1024 * 1024;

    private ThemeArt() {}

    /**
     * The picture's bytes: the kept ones, or a download unless the network is being spared. Null when
     * there are neither.
     */
    static byte[] bytes(File directory, String name, boolean sparing, Supplier<byte[]> download) {
        return bytes(directory, name, KEPT, sparing, download);
    }

    /** The same in a folder that holds up to {@code most}. */
    static byte[] bytes(File directory, String name, int most, boolean sparing, Supplier<byte[]> download) {
        File kept = new File(directory, name);
        byte[] held = read(kept);
        if (held != null) {
            kept.setLastModified(System.currentTimeMillis());
            return held;
        }
        if (sparing) return null;
        byte[] fetched = download.get();
        if (fetched == null || fetched.length == 0 || fetched.length > LARGEST) return null;
        keep(directory, kept, fetched, most);
        return fetched;
    }

    /** A whole file, or null where there is none to read. */
    static byte[] read(File file) {
        long length = file.length();
        if (!file.isFile() || length <= 0 || length > LARGEST) return null;
        byte[] read = new byte[(int) length];
        try (InputStream in = new FileInputStream(file)) {
            for (int at = 0; at < read.length;) {
                int got = in.read(read, at, read.length - at);
                if (got < 0) return null;
                at += got;
            }
            return read;
        } catch (IOException unreadable) { return null; }
    }

    private static void keep(File directory, File file, byte[] data, int most) {
        if (!write(directory, file, data)) return;
        File[] all = directory.listFiles();
        if (all == null || all.length <= most) return;
        Arrays.sort(all, (a, b) -> Long.compare(a.lastModified(), b.lastModified()));
        for (int i = 0, over = all.length - most; over > 0 && i < all.length; i++) {
            // The one just written stays, even where the clock says otherwise.
            if (!all[i].equals(file) && all[i].delete()) over--;
        }
    }

    /** Puts a whole file in its place, or leaves everything as it was. */
    static boolean write(File directory, File file, byte[] data) {
        if (!directory.isDirectory() && !directory.mkdirs()) return false;
        File next = new File(directory, file.getName() + ".next");
        try (FileOutputStream out = new FileOutputStream(next)) {
            out.write(data);
        } catch (IOException full) {
            next.delete();
            return false;
        }
        if (next.renameTo(file)) return true;
        next.delete();
        return false;
    }

    /**
     * The kept file's name for an address: from its path alone, since the host and the query of the same
     * picture change from one answer to the next.
     */
    static String name(String address) {
        int query = address.indexOf('?');
        String bare = query < 0 ? address : address.substring(0, query);
        int scheme = bare.indexOf("//");
        int path = bare.indexOf('/', scheme < 0 ? 0 : scheme + 2);
        return Integer.toHexString((path < 0 ? bare : bare.substring(path)).hashCode()) + ".img";
    }

    /** Removes everything kept, at sign-out. */
    static void clear(File directory) {
        File[] all = directory.listFiles();
        if (all != null) for (File file : all) file.delete();
        directory.delete();
    }
}
