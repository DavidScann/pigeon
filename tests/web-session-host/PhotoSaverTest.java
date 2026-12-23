package org.messengpui.nativeapp;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.RejectedExecutionException;

/** What "Save photos" writes to the gallery, and all the cases in which it writes nothing. All made up. */
public final class PhotoSaverTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static final class Phone implements PhotoSaver.Phone {
        long since = -1;
        boolean hidden, savable = true, writes = true;
        String stored = "";
        final List<byte[]> saved = new ArrayList<>();
        final List<String> names = new ArrayList<>();
        public long since() { return since; }
        public boolean hidden() { return hidden; }
        public boolean savable(String thread, String id, long asked) { return savable; }
        public boolean save(byte[] data, String name, String mime) {
            if (!writes) return false;
            saved.add(data.clone());
            names.add(name + " " + mime);
            return true;
        }
        public String saved() { return stored; }
        public void saved(String lines) { stored = lines; }
    }

    private static final Phone phone = new Phone();
    private static final ArrayDeque<Runnable> work = new ArrayDeque<>(), main = new ArrayDeque<>();
    private static boolean busy;
    private static final PhotoSaver saver = new PhotoSaver(phone, "100", task -> {
        if (busy) throw new RejectedExecutionException();
        work.add(task);
    }, main::add);

    private static void run() {
        while (!work.isEmpty() || !main.isEmpty()) {
            if (!work.isEmpty()) work.remove().run();
            else main.remove().run();
        }
    }

    private static NativeInbox.Message row(String id, String sender, int kind, boolean unsent) {
        return new NativeInbox.Message(id, "t", sender, "", 5, null, null, null, false, 0, null, true, kind, false,
                unsent, "", null, false, "", "");
    }

    private static byte[] jpeg(int last) { return new byte[] {(byte) 0xff, (byte) 0xd8, (byte) 0xff, (byte) last}; }

    private static int offered(NativeInbox.Message row, byte[] data) {
        saver.offer(row, data);
        run();
        return phone.saved.size();
    }

    public static void main(String[] args) {
        NativeInbox.Message photo = row("m", "200", NativeInbox.KIND_IMAGE, false);
        check(offered(photo, jpeg(1)) == 0 && work.isEmpty(), "off by default");
        phone.since = 10;
        check(offered(row("m", "100", NativeInbox.KIND_IMAGE, false), jpeg(1)) == 0, "one's own");
        check(offered(row("m", "200", NativeInbox.KIND_IMAGE, true), jpeg(1)) == 0, "unsent");
        check(offered(row("m", "200", NativeInbox.KIND_STICKER, false), jpeg(1)) == 0, "a sticker");
        check(offered(row("m", "200", NativeInbox.KIND_VIDEO, false), jpeg(1)) == 0, "a video");
        check(offered(photo, "GIF89a.".getBytes()) == 0, "a moving picture");
        check(offered(photo, "not a picture".getBytes()) == 0, "not a picture");
        check(offered(photo, null) == 0 && offered(photo, new byte[0]) == 0, "nothing");
        phone.savable = false;
        check(offered(photo, jpeg(1)) == 0, "the inbox says it disappears, or is older than the switch");
        phone.savable = true;
        phone.hidden = true;
        check(offered(photo, jpeg(1)) == 0, "app lock hides the app");
        phone.hidden = false;

        byte[] data = jpeg(1);
        saver.offer(photo, data);
        data[3] = 9;
        run();
        check(phone.saved.size() == 1 && phone.saved.get(0)[3] == 1, "saved as it was offered");
        check(phone.names.get(0).startsWith("Photo ") && phone.names.get(0).endsWith(".jpg image/jpeg"),
                phone.names.get(0));
        check(offered(photo, jpeg(1)) == 1, "once");
        check(offered(photo, jpeg(2)) == 2, "another picture of the same message");
        check(offered(row("n", "200", NativeInbox.KIND_IMAGE, false), jpeg(1)) == 3, "the same picture, another message");
        check(!phone.stored.contains("m\n") && phone.stored.split("\n").length == 3, "keys only, one to a picture");

        phone.writes = false;
        check(offered(row("o", "200", NativeInbox.KIND_IMAGE, false), jpeg(1)) == 3, "a failed write");
        phone.writes = true;
        check(offered(row("o", "200", NativeInbox.KIND_IMAGE, false), jpeg(1)) == 4, "is tried again");

        busy = true;
        check(offered(row("p", "200", NativeInbox.KIND_IMAGE, false), jpeg(1)) == 4, "a busy worker");
        busy = false;

        saver.offer(row("q", "200", NativeInbox.KIND_IMAGE, false), jpeg(1));
        phone.since = -1;
        run();
        check(phone.saved.size() == 4, "turned off before it was written");
        phone.since = 20;
        saver.offer(row("q", "200", NativeInbox.KIND_IMAGE, false), jpeg(1));
        phone.since = 30;
        run();
        check(phone.saved.size() == 4, "off and on again since it was offered");

        StringBuilder full = new StringBuilder();
        for (int i = 0; i < PhotoSaver.REMEMBERED; i++) full.append("k").append(i).append('\n');
        phone.stored = full.toString();
        check(offered(row("r", "200", NativeInbox.KIND_IMAGE, false), jpeg(1)) == 5, "with a full memory");
        String[] kept = phone.stored.split("\n");
        check(kept.length == PhotoSaver.REMEMBERED && "k1".equals(kept[0]), "the oldest makes room");
        System.out.println("PhotoSaverTest: " + checks + " checks passed");
    }
}
