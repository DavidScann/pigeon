package org.messengpui.nativeapp;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.Arrays;

public final class AttachmentInputTest {
    private static void refused(byte[] source, long hint) throws IOException {
        try {
            AttachmentInput.read(new ByteArrayInputStream(source), hint);
            throw new AssertionError("incomplete file accepted");
        } catch (IOException expected) { }
    }
    public static void main(String[] args) throws Exception {
        for (int size : new int[]{1, 25, 32768, 32769, 120000, AttachmentInput.LIMIT}) {
            byte[] source = new byte[size];
            Arrays.fill(source, (byte)0x8f);
            for (long hint : new long[]{-1, 0, size, size/2, Math.min(size+1, AttachmentInput.LIMIT)}) {
                if (!Arrays.equals(source, AttachmentInput.read(new ByteArrayInputStream(source),hint)))
                    throw new AssertionError("size mismatch");
            }
        }
        refused(new byte[0], -1);
        refused(new byte[1], Long.MAX_VALUE);
        refused(new byte[AttachmentInput.LIMIT+1], AttachmentInput.LIMIT);
        refused(new byte[AttachmentInput.LIMIT+1], -1);
        InputStream broken = new InputStream() {
            int count;
            public int read() throws IOException { if (++count>70) throw new IOException(); return 23; }
        };
        try { AttachmentInput.read(broken,64); throw new AssertionError("short I/O failure accepted"); }
        catch (IOException expected) { }
        System.out.println("AttachmentInputTest passed");
    }
}
