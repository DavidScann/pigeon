package org.messengpui.nativeapp;

import java.io.IOException;
import java.io.InputStream;
import java.util.Arrays;

/** Read a whole file or fail. A reported size is a hint, never permission to return a partial file. */
final class AttachmentInput {
    static final int LIMIT = 8 * 1024 * 1024;

    private AttachmentInput() {}

    static byte[] read(InputStream in, long expected) throws IOException {
        if (expected > LIMIT) throw new IOException("Attachment is too large");
        byte[] bytes = new byte[expected > 0 ? (int)expected : 32768];
        int used = 0;
        boolean returned = false;
        try {
            while (true) {
                int n = used == bytes.length ? 0 : in.read(bytes, used, bytes.length - used);
                if (n < 0) break;
                if (n > 0) { used += n; continue; }
                // Probe EOF before growing, also for a file exactly at the cap.
                int next = in.read();
                if (next < 0) break;
                if (used == LIMIT) throw new IOException("Attachment is too large");
                if (used == bytes.length) {
                    byte[] old = bytes;
                    bytes = Arrays.copyOf(old, Math.min(LIMIT, Math.max(32768, used * 2)));
                    Arrays.fill(old, (byte)0);
                }
                bytes[used++] = (byte)next;
            }
            if (used == 0) throw new IOException("Empty attachment");
            if (used < bytes.length) return Arrays.copyOf(bytes, used);
            returned = true;
            return bytes;
        } finally {
            if (!returned) Arrays.fill(bytes, (byte)0);
        }
    }
}
