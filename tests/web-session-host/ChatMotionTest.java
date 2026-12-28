package org.messengpui.nativeapp;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;

/** Which pictures of a chat move, with made-up views, worker and clock. */
public final class ChatMotionTest {
    private static int checks;

    private static void check(boolean condition, String message) {
        checks++;
        if (!condition) throw new AssertionError(message);
    }

    private static final class View {
        /** Lower edge on screen, or -1 when off it. */
        int edge;
        View(int edge) { this.edge = edge; }
    }

    private static class Picture implements ChatMotion.Mover, ChatMotion.Clip {
        int prepared, starts, stops;
        boolean running, still;
        @Override public ChatMotion.Mover prepare() {
            prepared++;
            return still ? null : this;
        }
        @Override public void start() { starts++; running = true; }
        @Override public void stop() { stops++; running = false; }
    }

    private static final class Phone implements ChatMotion.Host<View> {
        boolean allowed = true, full;
        final ArrayDeque<Runnable> work = new ArrayDeque<>(), posts = new ArrayDeque<>();
        final List<Runnable> timers = new ArrayList<>();
        @Override public boolean allowed() { return allowed; }
        @Override public int shows(View view) { return view.edge; }
        @Override public boolean work(Runnable task) {
            if (full) return false;
            work.add(task);
            return true;
        }
        @Override public void post(Runnable task) { posts.add(task); }
        @Override public void later(Runnable task, long delay) {
            check(delay == ChatMotion.SETTLE_MS, "settle delay");
            timers.add(task);
        }
        @Override public void cancel(Runnable task) { timers.remove(task); }

        void settle() {
            for (Runnable task : new ArrayList<>(timers)) {
                timers.remove(task);
                task.run();
            }
        }
        void run() {
            while (!work.isEmpty() || !posts.isEmpty()) {
                while (!work.isEmpty()) work.remove().run();
                while (!posts.isEmpty()) posts.remove().run();
            }
        }
        void rest(ChatMotion<View> motion) {
            motion.place();
            settle();
            run();
        }
    }

    private static int running(Picture... pictures) {
        int count = 0;
        for (Picture picture : pictures) if (picture.running) count++;
        return count;
    }

    public static void main(String[] args) {
        newestTwoMove();
        videosTakeMoreRoom();
        leavingStops();
        rebinding();
        stillsAndLateResults();
        notAllowed();
        headers();
        files();
        System.out.println("ChatMotionTest: " + checks + " checks");
    }

    private static void videosTakeMoreRoom() {
        Phone phone = new Phone();
        ChatMotion<View> motion = new ChatMotion<>(phone, 4);
        class Video extends Picture { @Override public int cost() { return ChatMotion.VIDEO_COST; } }
        Picture first = new Video(), second = new Video(), sticker = new Picture();
        motion.offer(new View(500), "a", first);
        motion.offer(new View(300), "b", second);
        motion.offer(new View(100), "c", sticker);
        phone.rest(motion);
        check(first.running && !second.running && sticker.running, "one video, and a sticker in the room it leaves");
    }

    private static void newestTwoMove() {
        Phone phone = new Phone();
        ChatMotion<View> motion = new ChatMotion<>(phone, 2);
        motion.place();
        check(phone.timers.isEmpty(), "nothing is scheduled for a chat with nothing to move");
        View top = new View(100), middle = new View(300), bottom = new View(500);
        Picture a = new Picture(), b = new Picture(), c = new Picture();
        motion.offer(top, "a", a);
        motion.offer(middle, "b", b);
        motion.offer(bottom, "c", c);
        motion.place();
        check(phone.work.isEmpty(), "nothing is read while the list may still be moving");
        motion.place();
        check(phone.timers.size() == 1, "one settle timer, restarted");
        phone.settle();
        check(phone.work.size() == 2, "only as many are read as may move");
        phone.run();
        check(running(a, b, c) == 2 && b.running && c.running, "the two newest on screen move");
        check(a.prepared == 0, "the third is never read");
        motion.place();
        check(phone.timers.size() == 1, "a waiting picture keeps being offered a place");
        phone.settle();
        phone.run();
        check(running(a, b, c) == 2 && a.prepared == 0, "no third one moves");
    }

    private static void leavingStops() {
        Phone phone = new Phone();
        ChatMotion<View> motion = new ChatMotion<>(phone, 2);
        View top = new View(100), bottom = new View(500);
        Picture a = new Picture(), b = new Picture();
        motion.offer(top, "a", a);
        motion.offer(bottom, "b", b);
        phone.rest(motion);
        check(running(a, b) == 2, "both move");
        motion.place();
        check(phone.timers.isEmpty(), "nothing left to start, nothing scheduled");
        top.edge = -1;
        motion.place();
        check(!a.running && a.stops == 1 && b.running, "the one that left stops at once");
        check(phone.timers.isEmpty(), "an off-screen picture schedules nothing");
        top.edge = 90;
        phone.rest(motion);
        check(a.running && a.starts == 2, "it moves again when back");
        motion.rest();
        check(running(a, b) == 0 && phone.timers.isEmpty(), "a covered screen stops everything");
        phone.rest(motion);
        check(running(a, b) == 2, "and goes on when placed again");
        motion.clear();
        check(running(a, b) == 0, "leaving the chat stops everything");
        motion.place();
        check(phone.timers.isEmpty(), "and forgets it");
    }

    private static void rebinding() {
        Phone phone = new Phone();
        ChatMotion<View> motion = new ChatMotion<>(phone, 2);
        View view = new View(200);
        Picture a = new Picture(), b = new Picture();
        motion.offer(view, "a", a);
        phone.rest(motion);
        Picture again = new Picture();
        motion.offer(view, "a", again);
        check(a.running && a.stops == 0 && motion.moving(view, "a"), "bound again with the same message");
        motion.keep(view, "a");
        check(a.running, "kept for the same message");
        check(!motion.moving(view, "b"), "not moving another message");
        motion.keep(view, "b");
        check(!a.running && !motion.moving(view, "a"), "given another message, the animation is released");
        motion.offer(view, "b", b);
        phone.rest(motion);
        check(b.running, "the new message moves");
        motion.offer(view, "a", again);
        check(!b.running && b.stops == 1, "offering another releases the old one");
        motion.drop(view);
        motion.place();
        check(phone.timers.isEmpty(), "a dropped view is forgotten");
    }

    private static void stillsAndLateResults() {
        Phone phone = new Phone();
        ChatMotion<View> motion = new ChatMotion<>(phone, 2);
        View one = new View(100), two = new View(200), three = new View(300);
        Picture a = new Picture(), b = new Picture(), still = new Picture();
        still.still = true;
        motion.offer(one, "a", a);
        motion.offer(two, "b", b);
        motion.offer(three, "still", still);
        phone.rest(motion);
        check(still.prepared == 1 && a.running && b.running, "a picture that does not move gives up its place");
        motion.drop(three);
        motion.offer(three, "still", still);
        a.running = false;
        phone.rest(motion);
        check(still.prepared == 1, "and is not read again in this chat");
        motion.clear();

        motion.offer(one, "a", a);
        int stops = a.stops, starts = a.starts;
        motion.place();
        phone.settle();
        motion.drop(one);
        phone.run();
        check(a.starts == starts && a.stops == stops + 1, "a result for a recycled view is released unstarted");

        motion.offer(two, "b", b);
        stops = b.stops;
        starts = b.starts;
        motion.place();
        phone.settle();
        two.edge = -1;
        phone.run();
        check(b.starts == starts && b.stops == stops + 1, "a result that arrives off screen is released");

        two.edge = 200;
        phone.full = true;
        phone.rest(motion);
        check(!b.running && phone.work.isEmpty(), "a full worker leaves the still");
        phone.full = false;
        phone.rest(motion);
        check(b.running, "and it is asked again");
    }

    private static void notAllowed() {
        Phone phone = new Phone();
        ChatMotion<View> motion = new ChatMotion<>(phone, 2);
        View view = new View(200);
        Picture a = new Picture();
        phone.allowed = false;
        motion.offer(view, "a", a);
        motion.place();
        check(phone.timers.isEmpty(), "with animations off nothing is scheduled");
        phone.allowed = true;
        phone.rest(motion);
        check(a.running, "allowed again");
        phone.allowed = false;
        motion.place();
        check(!a.running, "turning animations off stops it");
        phone.allowed = true;
        motion.place();
        phone.allowed = false;
        phone.settle();
        check(phone.work.isEmpty(), "turned off while waiting to settle, nothing is read");
        phone.allowed = true;
        motion.place();
        phone.settle();
        phone.allowed = false;
        int starts = a.starts;
        phone.run();
        check(a.starts == starts && !a.running, "a late result does not start when no longer allowed");
    }

    private static byte[] header(String text, int length) {
        byte[] data = new byte[length];
        for (int i = 0; i < text.length() && i < length; i++) data[i] = (byte)text.charAt(i);
        return data;
    }

    private static void headers() {
        check(ChatMotion.animated(header("GIF89a", 40)), "GIF");
        check(ChatMotion.animated(header("GIF87a", 40)), "older GIF");
        byte[] webp = header("RIFF0000WEBPVP8X", 40);
        check(!ChatMotion.animated(webp), "a still WebP with an extended header");
        webp[20] = 2;
        check(ChatMotion.animated(webp), "an animated WebP");
        check(!ChatMotion.animated(header("RIFF0000WEBPVP8 ", 40)), "a plain WebP");
        check(!ChatMotion.animated(header("\u00ff\u00d8\u00ff", 40)), "a JPEG");
        check(!ChatMotion.animated(header("GIF89a", 8)) && !ChatMotion.animated(null), "too short to tell");
    }

    private static void files() {
        ChatMotion.Files files = new ChatMotion.Files(100);
        int era = files.era();
        byte[] mine = {1, 2, 3};
        files.put("a", mine, era);
        byte[] copy = files.get("a");
        check(copy != mine && copy[2] == 3 && files.bytes() == 3, "a copy is kept");
        copy[0] = 9;
        check(files.get("a")[0] == 1, "and a copy is handed out");
        files.put("big", new byte[101], era);
        check(files.get("big") == null && files.bytes() == 3, "a file over the budget is not kept");
        files.put("b", new byte[60], era);
        files.get("a");
        files.put("c", new byte[60], era);
        check(files.get("b") == null && files.get("a") != null && files.bytes() == 63,
                "the least recently used goes first");
        files.put("c", new byte[10], era);
        check(files.bytes() == 13, "replacing does not count twice");
        files.keep(java.util.Collections.singleton("a"));
        check(files.bytes() == 3 && files.get("a") != null && files.get("c") == null, "only what is on screen stays");
        files.clear();
        check(files.bytes() == 0 && files.get("a") == null, "cleared");
        files.put("late", mine, era);
        check(files.get("late") == null, "a file read before the chat was left is not kept after");
    }
}
