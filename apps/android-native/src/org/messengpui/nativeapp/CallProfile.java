package org.messengpui.nativeapp;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;

/**
 * What Meta's call page keeps between calls. The page is a device of its own in an encrypted call, with its own
 * keys. Were they thrown away, each call would add another device to the account, and the server soon refuses
 * more. So they stay, for one account, until that account signs out here. The session's cookies never stay.
 */
final class CallProfile {
    /** Browser data of the call's process is kept apart under this name. */
    static final String NAME = "call";

    private final File owner;
    private final File[] kept;

    /** @param data the app's own directory, where WebView keeps what belongs to {@link #NAME} */
    CallProfile(File data, File cache, File noBackup) {
        owner = new File(noBackup, "call-owner");
        kept = new File[]{new File(data, "app_webview_" + NAME), new File(cache, "webview_" + NAME)};
    }

    /** Before the first WebView of the process: another account's data is erased. False if it can't be. */
    boolean open(String account) {
        try {
            if (owner.exists() && account.equals(new String(Files.readAllBytes(owner.toPath()), StandardCharsets.UTF_8))) return true;
            if (!forget()) return false;
            Files.write(owner.toPath(), account.getBytes(StandardCharsets.UTF_8));
            return true;
        } catch (IOException unreadable) {
            return false;
        }
    }

    /** With no call under way. The owner goes last, so that what is left over is never taken for the next account's. */
    boolean forget() {
        boolean gone = true;
        for (File each : kept) gone &= erase(each);
        return gone && (!owner.exists() || owner.delete());
    }

    private static boolean erase(File file) {
        if (!Files.isSymbolicLink(file.toPath())) {
            File[] inside = file.listFiles();
            if (inside != null) for (File each : inside) erase(each);
        }
        return file.delete() || !file.exists();
    }
}
