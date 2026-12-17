package org.messengpui.nativeapp;

import android.content.Context;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.file.FileAlreadyExistsException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;

/** Publish a bundled test inbox once, on a worker in the launcher's process. */
final class InboxSeed {
    private static final int MAX_BYTES = 1024 * 1024;
    private static final String DATABASE = "inbox.sqlite";
    private static final Object PUBLICATION_LOCK = new Object();

    private InboxSeed() {}

    static void seedOnce(Context app) throws IOException {
        Path directory = app.getFilesDir().toPath();
        Path inbox = directory.resolve(DATABASE);
        if (!needsSeed(inbox)) return;
        Path stage = Files.createTempFile(directory, "inbox-demo-", ".tmp");
        try {
            try (InputStream asset = app.getAssets().open(DATABASE);
                 FileOutputStream output = new FileOutputStream(stage.toFile())) {
                byte[] buffer = new byte[16384];
                int total = 0;
                int count;
                while ((count = asset.read(buffer, 0, Math.min(buffer.length, MAX_BYTES - total + 1))) != -1) {
                    total += count;
                    if (count == 0 || total > MAX_BYTES) throw new IOException("Invalid inbox asset");
                    output.write(buffer, 0, count);
                }
                if (total == 0) throw new IOException("Empty inbox asset");
                output.getFD().sync();
            }
            // Android denies hard links in the app sandbox. Only this launcher
            // writes the test inbox, in a single process. Serialize publication
            // across recreations and move within filesDir without REPLACE_EXISTING.
            synchronized (PUBLICATION_LOCK) {
                if (!needsSeed(inbox)) return;
                try {
                    Files.move(stage, inbox);
                } catch (FileAlreadyExistsException winner) {
                    // Preserve even a malformed or empty existing file.
                }
            }
        } finally {
            Files.deleteIfExists(stage);
        }
    }

    private static boolean needsSeed(Path inbox) throws IOException {
        if (!Files.notExists(inbox, LinkOption.NOFOLLOW_LINKS)) return false;
        checkSidecars(inbox);
        return true;
    }

    // In the packet test, refuse recovery files even alongside a database.
    // Opening a reader against an unexpected WAL could itself affect sidecars.
    static String existingPath(Context app) throws IOException {
        Path inbox = app.getFilesDir().toPath().resolve(DATABASE);
        checkSidecars(inbox);
        if (!Files.isRegularFile(inbox, LinkOption.NOFOLLOW_LINKS)) throw new IOException("Missing inbox");
        return inbox.toString();
    }

    private static void checkSidecars(Path inbox) throws IOException {
        for (String suffix : new String[]{"-journal", "-wal", "-shm"}) {
            if (!Files.notExists(inbox.resolveSibling(DATABASE + suffix), LinkOption.NOFOLLOW_LINKS)) {
                throw new IOException("Found an inbox recovery file");
            }
        }
    }
}
