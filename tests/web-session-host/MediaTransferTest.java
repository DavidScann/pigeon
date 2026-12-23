package org.messengpui.nativeapp;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.lang.management.ManagementFactory;
import java.nio.file.Files;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Arrays;

/** Large attachments: the private file they are held in, its room, its end, and the transfer that makes it. */
public final class MediaTransferTest {
    private static final int LARGE = AttachmentInput.LIMIT + 4097;
    private static File root;

    private static void check(boolean value, String what) {
        if (!value) throw new AssertionError(what);
    }

    private static byte at(long position) { return (byte) (position * 31 % 251); }

    private static void fill(File file, long size) throws IOException {
        byte[] piece = new byte[64 * 1024];
        try (OutputStream out = new FileOutputStream(file)) {
            long written = 0;
            while (written < size) {
                int count = (int) Math.min(piece.length, size - written);
                for (int i = 0; i < count; i++) piece[i] = at(written + i);
                out.write(piece, 0, count);
                written += count;
            }
        }
    }

    private static File made(long size) throws IOException {
        File file = File.createTempFile("made", "", root);
        fill(file, size);
        return file;
    }

    /** Counts and checks what is written without keeping it. */
    private static final class Checked extends OutputStream {
        long count;
        boolean right = true;

        @Override public void write(int b) { write(new byte[] {(byte) b}, 0, 1); }

        @Override public void write(byte[] bytes, int offset, int length) {
            for (int i = 0; i < length; i++) right &= bytes[offset + i] == at(count + i);
            count += length;
        }
    }

    private static void held() throws IOException {
        File file = made(LARGE);
        MediaData data = MediaData.adopt(file);
        check(!file.exists(), "no name is left");
        check(data.length() == LARGE && data.bytes() == null && MediaData.held() == LARGE, "held on disk");
        byte[] head = data.head();
        check(head.length == 64 && head[1] == at(1) && head[63] == at(63), "its head");
        byte[] some = new byte[100];
        check(data.readAt(LARGE - 10, some, 0, 100) == 10 && some[9] == at(LARGE - 1), "the end");
        check(data.readAt(LARGE, some, 0, 100) == -1 && data.readAt(-1, some, 0, 1) == -1, "outside");
        check(data.readAt(LARGE, some, 0, 0) == 0, "nothing asked");
        check(data.readAt(5, some, 3, 4) == 4 && some[3] == at(5) && some[6] == at(8), "a place");
        Checked whole = new Checked();
        data.writeTo(whole);
        check(whole.right && whole.count == LARGE, "all of it");
        try (InputStream in = data.stream()) {
            check(in.markSupported(), "a decoder may go back");
            in.mark(16);
            check(in.read() == 0 && in.read() == (at(1) & 255), "from the start");
            in.reset();
            check(in.read() == 0 && in.skip(LARGE) == LARGE - 1 && in.read() == -1, "skipped to the end");
        }

        MediaData other = data.share();
        data.release();
        data.release();
        check(data.readAt(0, some, 0, 1) == -1 && data.head().length == 0 && data.share() == null,
                "one that let go reads nothing");
        check(other.readAt(1, some, 0, 1) == 1 && some[0] == at(1) && MediaData.held() == LARGE,
                "the other still does");
        boolean refused = false;
        try { data.writeTo(new Checked()); }
        catch (IOException expected) { refused = true; }
        check(refused, "not half a file");
        other.release();
        check(MediaData.held() == 0 && other.readAt(0, some, 0, 1) == -1, "gone with the last");

        data = MediaData.adopt(made(LARGE));
        other = data.share();
        data.revoke();
        check(MediaData.held() == 0 && data.readAt(0, some, 0, 1) == -1 && other.readAt(0, some, 0, 1) == -1
                && other.share() == null, "a removed message's file goes from every holder");
        data.release();
        other.release();

        data = MediaData.adopt(made(LARGE));
        other = MediaData.adopt(made(LARGE + 1));
        MediaData.revokeAll();
        check(MediaData.held() == 0 && data.readAt(0, some, 0, 1) == -1 && other.readAt(0, some, 0, 1) == -1,
                "signing out drops them all");

        File small = made(AttachmentInput.LIMIT);
        data = MediaData.adopt(small);
        check(!small.exists() && data.bytes() != null && data.bytes().length == AttachmentInput.LIMIT
                && MediaData.held() == 0, "a small one is read into memory");
        byte[] bytes = data.bytes();
        check(bytes[1] == at(1), "read");
        data.release();
        check(bytes[1] == 0 && data.bytes() == null, "and wiped");

        File empty = made(0);
        refused = false;
        try { MediaData.adopt(empty); }
        catch (IOException expected) { refused = true; }
        check(refused && !empty.exists(), "an empty file is refused and removed");
        check(MediaData.of(null) == null, "nothing stays nothing");
    }

    private static void room() {
        long free = 10L << 30, most = MediaFiles.LARGEST;
        check(MediaFiles.room(free, 0, false) == most && MediaFiles.room(free, 0, true) == most, "one file");
        check(MediaFiles.room(free, MediaFiles.CAP - 5, false) == 5, "what is left of the cap");
        check(MediaFiles.room(free, MediaFiles.CAP + 5, false) == 0, "never less than none");
        check(MediaFiles.room(MediaFiles.RESERVE + 1000, 0, false) == 1000, "the reserve stays free");
        check(MediaFiles.room(MediaFiles.RESERVE + 1000, 0, true) == 500, "an encrypted one is there twice");
        check(MediaFiles.room(5, 0, false) == 0, "a full disk");
    }

    private static void files() throws IOException {
        MediaFiles files = new MediaFiles(new File(root, "media"));
        long first = files.take(false, MediaFiles.LARGEST);
        check(files.directory.isDirectory() && first == MediaFiles.LARGEST, "made and given");
        long second = files.take(false, MediaFiles.LARGEST), third = files.take(false, MediaFiles.LARGEST);
        check(second + third == 2 * first && files.take(false, MediaFiles.LARGEST) == 0, "the cap holds them all");
        MediaFiles.giveBack(first);
        check(files.take(true, 7) == 7, "no more than asked");
        MediaFiles.giveBack(7);
        MediaFiles.giveBack(second);
        MediaFiles.giveBack(third);

        fill(new File(files.directory, "left"), 3);
        files.sweep();
        check(files.directory.list().length == 0, "what a killed process left is erased");
        new MediaFiles(new File(root, "never-made")).sweep();
    }

    /** Stands in for the native side. */
    private static final class Fake implements MediaTransfer.Calls {
        Object result;
        int why, ended, cancels;
        long room, token;
        String directory;
        Runnable during = () -> {};

        @Override public long begin() { return 7; }
        @Override public long[] progress(long transfer) { return new long[] {transfer, 100}; }
        @Override public void cancel(long transfer) { cancels++; }
        @Override public int end(long transfer) { ended++; return why; }

        @Override public Object open(long session, String thread, String message, long token, String directory,
                long room, long transfer) {
            this.token = token;
            this.room = room;
            this.directory = directory;
            during.run();
            return result;
        }
    }

    private static MediaData fetch(MediaTransfer transfer, Fake calls, MediaFiles files) {
        return transfer.fetch(calls, files, 1, "t", "m", 5);
    }

    private static void transfers() throws IOException {
        MediaFiles files = new MediaFiles(new File(root, "transfers"));
        Fake calls = new Fake();
        calls.result = new byte[] {1, 2};
        MediaTransfer transfer = new MediaTransfer(false);
        check(transfer.progress() == null, "not running");
        calls.during = () -> check(transfer.progress()[0] == 7, "running");
        MediaData data = fetch(transfer, calls, files);
        check(data.bytes().length == 2 && calls.ended == 1 && calls.room == MediaFiles.LARGEST
                && calls.token == 5 && calls.directory.equals(files.directory.getAbsolutePath())
                && transfer.progress() == null, "bytes");
        data.release();

        calls = new Fake();
        File large = made(LARGE);
        calls.result = large.getPath();
        data = fetch(new MediaTransfer(false), calls, files);
        check(data.length() == LARGE && !large.exists(), "a file");
        // Its room went back, and what is held still counts.
        check(files.take(false, MediaFiles.CAP) == MediaFiles.LARGEST, "room");
        MediaFiles.giveBack(MediaFiles.LARGEST);
        data.release();

        for (int why : new int[] {MediaTransfer.CANCELLED, MediaTransfer.TOO_LARGE, MediaTransfer.NO_ROOM,
                MediaTransfer.FAILED, 0}) {
            calls = new Fake();
            calls.why = why;
            MediaTransfer failed = new MediaTransfer(false);
            check(fetch(failed, calls, files) == null && calls.ended == 1
                    && failed.failure() == (why == 0 ? MediaTransfer.FAILED : why), "why " + why);
        }

        calls = new Fake();
        calls.why = MediaTransfer.NO_ROOM;
        MediaTransfer unasked = new MediaTransfer(true);
        check(fetch(unasked, calls, files) == null && calls.room == AttachmentInput.LIMIT
                && unasked.failure() == MediaTransfer.HELD, "a large one waits on a metered network");
        calls.why = MediaTransfer.FAILED;
        unasked = new MediaTransfer(true);
        check(fetch(unasked, calls, files) == null && unasked.failure() == MediaTransfer.FAILED, "not every failure");

        calls = new Fake();
        MediaTransfer before = new MediaTransfer(false);
        before.cancel();
        check(fetch(before, calls, files) == null && calls.directory == null
                && before.failure() == MediaTransfer.CANCELLED, "cancelled before it starts");

        calls = new Fake();
        large = made(LARGE);
        calls.result = large.getPath();
        MediaTransfer stopped = new MediaTransfer(false);
        calls.during = stopped::cancel;
        check(fetch(stopped, calls, files) == null && calls.cancels == 1 && !large.exists()
                && MediaData.held() == 0 && stopped.failure() == MediaTransfer.CANCELLED,
                "what arrives after a cancel is not given");

        calls = new Fake();
        MediaTransfer signedOut = new MediaTransfer(false);
        calls.during = MediaTransfer::cancelAll;
        check(fetch(signedOut, calls, files) == null && calls.cancels == 1 && signedOut.cancelled(),
                "signing out stops what runs");
        MediaTransfer.cancelAll();
        check(files.take(false, MediaFiles.CAP) == MediaFiles.LARGEST, "all room given back");
        MediaFiles.giveBack(MediaFiles.LARGEST);
    }

    private static void words() {
        int limit = AttachmentInput.LIMIT;
        check(MediaProgress.line(null) == null, "nothing runs");
        check(MediaProgress.line(new long[] {limit, limit}) == null, "not a large one");
        check(MediaProgress.line(new long[] {12_400_000, 40_000_000}).equals("12 MB of 40 MB"), "how far");
        check(MediaProgress.line(new long[] {limit, 0}) == null, "unstated and small so far");
        check(MediaProgress.line(new long[] {20_000_000, 0}).equals("20 MB"), "unstated and large");
        check(MediaProgress.refusal(MediaTransfer.NO_ROOM).contains("free space"), "no room");
        check(MediaProgress.refusal(MediaTransfer.TOO_LARGE).contains("100 MB"), "too large");
        check(MediaProgress.refusal(MediaTransfer.CANCELLED).equals("Cancelled"), "cancelled");
        check(!MediaProgress.refusal(MediaTransfer.FAILED).contains("8 MiB"), "failed");
    }

    private static byte[] digest(MediaData data) throws IOException, NoSuchAlgorithmException {
        MessageDigest sha = MessageDigest.getInstance("SHA-256");
        data.writeTo(new OutputStream() {
            @Override public void write(int b) { sha.update((byte) b); }
            @Override public void write(byte[] bytes, int offset, int length) { sha.update(bytes, offset, length); }
        });
        return sha.digest();
    }

    /**
     * Saving and sharing a large file takes the same memory whatever its size: what one thread allocates
     * while it copies 5, 25 and 100 MiB, under a heap set below the largest.
     */
    private static void memory() throws IOException, NoSuchAlgorithmException {
        com.sun.management.ThreadMXBean threads =
                (com.sun.management.ThreadMXBean) ManagementFactory.getThreadMXBean();
        long id = Thread.currentThread().getId();
        ShareOut share = new ShareOut();
        File directory = new File(root, ShareOut.DIRECTORY);
        for (int mib : new int[] {5, 25, 100}) {
            long size = (long) mib << 20;
            File file = made(size);
            long before = threads.getThreadAllocatedBytes(id);
            long used;
            if (size <= AttachmentInput.LIMIT) {
                MediaData data = MediaData.adopt(file);
                data.release();
                used = threads.getThreadAllocatedBytes(id) - before;
                System.out.println("PEAK java open " + mib + " MiB (in memory): " + used + " bytes allocated");
                continue;
            }
            MediaData data = MediaData.adopt(file);
            byte[] first = digest(data);
            ShareOut.Live live = share.publish(directory, data, "a.bin", "application/octet-stream", 1);
            check(live.file.length() == size, "shared whole");
            used = threads.getThreadAllocatedBytes(id) - before;
            System.out.println("PEAK java open, save and share " + mib + " MiB: " + used + " bytes allocated");
            check(used < 2 << 20, "no more than a few pieces: " + used);
            MediaData copy = MediaData.adopt(Files.copy(live.file.toPath(), new File(root, "copy").toPath())
                    .toFile());
            check(Arrays.equals(digest(copy), first), "the same bytes");
            copy.release();
            data.release();
            share.erase(directory);
        }
        check(MediaData.held() == 0, "nothing kept");
    }

    public static void main(String[] args) throws Exception {
        root = Files.createTempDirectory("media-transfer-test").toFile();
        try {
            held();
            room();
            files();
            transfers();
            words();
            memory();
            ByteArrayOutputStream small = new ByteArrayOutputStream();
            MediaData data = MediaData.of(new byte[] {4, 5});
            data.writeTo(small);
            check(Arrays.equals(small.toByteArray(), new byte[] {4, 5}), "a small one writes the same way");
            data.release();
        } finally {
            delete(root);
        }
        System.out.println("MediaTransferTest passed");
    }

    private static void delete(File file) {
        File[] inside = file.listFiles();
        if (inside != null) for (File one : inside) delete(one);
        file.delete();
    }
}
