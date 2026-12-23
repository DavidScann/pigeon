package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.function.Consumer;

/** The one owner of voice playback, with a made-up player, sound focus and clock. */
public final class VoicePlayerTest {
    private static int checks;

    private static void check(boolean condition, String message) {
        checks++;
        if (!condition) throw new AssertionError(message);
    }

    private static final class Sound implements VoicePlayer.Engine {
        byte[] bytes;
        Runnable ready, ended, failed;
        int duration = 10_000, position, started, seeks;
        float speed;
        boolean playing, released, refuses;

        MediaData file;
        @Override public void load(MediaData read, Runnable onReady, Runnable onEnded, Runnable onFailed) {
            file = read;
            bytes = read.bytes();
            ready = onReady;
            ended = onEnded;
            failed = onFailed;
        }
        @Override public int duration() { return duration; }
        @Override public int position() { return position; }
        @Override public boolean start(float wanted) {
            check(!released, "a released player is not started");
            if (refuses) return false;
            started++;
            playing = true;
            speed = wanted;
            return true;
        }
        @Override public void pause() { playing = false; }
        @Override public void seek(int millis) {
            seeks++;
            position = millis;
        }
        @Override public void speed(float wanted) { speed = wanted; }
        @Override public void release() {
            playing = false;
            released = true;
        }
    }

    private static final class Outside implements VoicePlayer.Host {
        final List<Sound> sounds = new ArrayList<>();
        Runnable lost, task;
        boolean held, busy;
        String learned;

        @Override public VoicePlayer.Engine engine() {
            Sound sound = new Sound();
            sounds.add(sound);
            return sound;
        }
        @Override public boolean takeSound(Runnable taken) {
            if (busy) return false;
            lost = taken;
            held = true;
            return true;
        }
        @Override public void giveSound() { held = false; }
        @Override public void later(Runnable next, long delay) {
            check(delay == VoicePlayer.TICK_MS && task == null, "one tick at a time");
            task = next;
        }
        @Override public void cancel(Runnable next) { if (task == next) task = null; }
        @Override public void learned(String key, int millis) { learned = key + " " + millis; }

        Sound sound() { return sounds.get(sounds.size() - 1); }

        void tick() {
            Runnable next = task;
            task = null;
            if (next != null) next.run();
        }
    }

    private static final class Row implements VoicePlayer.Bubble {
        int phase, position, duration;
        float speed;
        @Override public void show(int p, int at, int length, float rate) {
            phase = p;
            position = at;
            duration = length;
            speed = rate;
        }
    }

    /** What a press asked to read, answered by the test. */
    private static final class Files implements VoicePlayer.Fetch {
        final List<Consumer<MediaData>> asked = new ArrayList<>();
        int cancelled;
        @Override public void fetch(Consumer<MediaData> done) { asked.add(done); }
        @Override public void cancel() { cancelled++; }
        byte[] answer(int index) {
            byte[] bytes = {1, 2, 3};
            asked.get(index).accept(MediaData.of(bytes));
            return bytes;
        }
    }

    private static boolean wiped(byte[] bytes) { return Arrays.equals(bytes, new byte[bytes.length]); }

    private static final class Case {
        final Outside out = new Outside();
        final VoicePlayer player = new VoicePlayer(out);
        final Row first = new Row(), second = new Row();
        final Files files = new Files();

        /** The first message, playing. */
        byte[] playing() {
            player.press(first, "a", 9000, files);
            byte[] bytes = files.answer(files.asked.size() - 1);
            out.sound().ready.run();
            return bytes;
        }
    }

    public static void main(String[] args) throws Exception {
        nothingHappensBeforeThePress();
        playsAndMoves();
        aSecondMessageStopsTheFirst();
        aLoadOvertakenByAnotherIsWiped();
        aRecycledRowLetsGo();
        leavingAndTurningEndIt();
        unsentOrExpiredEndsIt();
        soundTaken();
        damagedAndUnavailable();
        seekWhileLoading();
        speedIsKept();
        fromDisk();
        lengthsAndBars();
        System.out.println("VoicePlayerTest: " + checks + " checks passed");
    }

    private static void nothingHappensBeforeThePress() {
        Case c = new Case();
        c.player.show(c.first, "a", 9000);
        check(c.first.phase == VoicePlayer.IDLE && c.first.duration == 9000, "the stated length is shown");
        check(c.files.asked.isEmpty() && c.out.sounds.isEmpty() && c.out.task == null && !c.out.held,
                "a row reads no file, makes no player and runs no clock");
        c.player.pause();
        c.player.stop();
        c.player.seek("a", 0.5f);
        check(c.files.asked.isEmpty() && c.out.sounds.isEmpty(), "nothing to stop or seek");
    }

    private static void playsAndMoves() {
        Case c = new Case();
        c.player.press(c.first, "a", 9000, c.files);
        check(c.first.phase == VoicePlayer.LOADING && c.files.asked.size() == 1, "the press reads the file");
        check(c.out.task == null, "no clock while loading");
        byte[] bytes = c.files.answer(0);
        check(c.out.sound().bytes == bytes && c.first.phase == VoicePlayer.LOADING, "prepared from memory");
        c.out.sound().ready.run();
        check(c.first.phase == VoicePlayer.PLAYING && c.out.sound().playing && c.out.held, "plays with the sound");
        check(c.first.duration == 10_000 && "a 10000".equals(c.out.learned), "the true length is learned");
        c.out.sound().position = 1200;
        c.out.tick();
        check(c.first.position == 1200 && c.out.task != null, "the bar moves and the clock goes on");
        c.player.press(c.first, "a", 9000, c.files);
        check(c.first.phase == VoicePlayer.PAUSED && !c.out.sound().playing, "a second press pauses");
        check(c.out.task == null && !c.out.held, "paused: no clock and the sound is given back");
        check(!wiped(bytes), "the file stays for resuming");
        c.player.press(c.first, "a", 9000, c.files);
        check(c.first.phase == VoicePlayer.PLAYING && c.files.asked.size() == 1, "resumed without another read");
        c.out.sound().ended.run();
        check(c.first.phase == VoicePlayer.PAUSED && c.first.position == 10_000 && c.out.task == null && !c.out.held,
                "at its end it rests");
        c.player.press(c.first, "a", 9000, c.files);
        check(c.out.sound().position == 0 && c.first.phase == VoicePlayer.PLAYING, "and starts over");
        c.player.seek("b", 0.5f);
        check(c.out.sound().position == 0, "another message's bar moves nothing");
        c.player.seek("a", 0.5f);
        check(c.out.sound().position == 5000 && c.first.position == 5000, "dragged to the middle");
        c.player.seek("a", 7f);
        check(c.out.sound().position == 10_000, "never past the end");
    }

    private static void aSecondMessageStopsTheFirst() {
        Case c = new Case();
        byte[] one = c.playing();
        Sound before = c.out.sound();
        c.player.press(c.second, "b", 4000, c.files);
        check(before.released && wiped(one), "the first player is released and its file wiped");
        check(c.first.phase == VoicePlayer.IDLE && c.first.duration == 10_000, "its row rests, length kept");
        check(c.second.phase == VoicePlayer.LOADING && c.out.task == null && !c.out.held, "the second loads");
        c.files.answer(1);
        c.out.sound().ready.run();
        check(c.out.sounds.size() == 2 && c.second.phase == VoicePlayer.PLAYING, "only the second plays");
        // What the first one's player still says is too late.
        before.ended.run();
        before.failed.run();
        check(c.second.phase == VoicePlayer.PLAYING && c.out.held, "old callbacks change nothing");
    }

    private static void aLoadOvertakenByAnotherIsWiped() {
        Case c = new Case();
        c.player.press(c.first, "a", 0, c.files);
        c.player.press(c.second, "b", 0, c.files);
        byte[] late = c.files.answer(0);
        check(wiped(late) && c.out.sounds.isEmpty(), "bytes that arrive for the first are wiped unused");
        c.files.answer(1);
        c.out.sound().ready.run();
        check(c.second.phase == VoicePlayer.PLAYING, "the second plays");
        Case cancel = new Case();
        cancel.player.press(cancel.first, "a", 0, cancel.files);
        cancel.player.press(cancel.first, "a", 0, cancel.files);
        check(cancel.first.phase == VoicePlayer.IDLE && cancel.player.key() == null, "a press while loading cancels");
        check(wiped(cancel.files.answer(0)) && cancel.out.sounds.isEmpty(), "and nothing starts");
    }

    private static void aRecycledRowLetsGo() {
        Case c = new Case();
        c.playing();
        // The list gives the first row's view to another message.
        c.player.show(c.first, "b", 2000);
        check(c.first.phase == VoicePlayer.IDLE && c.first.duration == 2000, "it shows the other message");
        check(c.out.sound().playing && c.out.task == null, "playing goes on, with no row to move and no clock");
        c.out.sound().position = 3000;
        c.player.show(c.second, "a", 9000);
        check(c.second.phase == VoicePlayer.PLAYING && c.out.task != null, "the row that shows it again takes it up");
        c.out.tick();
        check(c.second.position == 3000 && c.first.position == 0, "only that row moves");
        c.player.forget(c.second);
        check(c.out.task == null && c.out.sound().playing, "a row that stops showing voice lets go too");
    }

    private static void leavingAndTurningEndIt() {
        Case c = new Case();
        byte[] bytes = c.playing();
        c.player.stop();
        check(c.out.sound().released && wiped(bytes) && !c.out.held && c.out.task == null,
                "leaving releases the player, wipes the file and gives the sound back");
        check(c.first.phase == VoicePlayer.IDLE && c.player.key() == null, "nothing is kept");
        // A screen turned or put away while the file is on its way.
        Case turned = new Case();
        turned.player.press(turned.first, "a", 0, turned.files);
        turned.player.pause();
        turned.files.answer(0);
        turned.out.sound().ready.run();
        check(turned.first.phase == VoicePlayer.PAUSED && !turned.out.sound().playing && !turned.out.held,
                "a load that ends while the screen is away does not start by itself");
        turned.player.press(turned.first, "a", 0, turned.files);
        check(turned.first.phase == VoicePlayer.PLAYING, "until it is pressed");
    }

    private static void unsentOrExpiredEndsIt() {
        Case c = new Case();
        byte[] bytes = c.playing();
        c.player.check(answer -> answer.accept(false));
        check(c.out.sound().playing, "a message still there goes on");
        c.player.check(answer -> answer.accept(true));
        check(c.out.sound().released && wiped(bytes) && c.player.key() == null, "a gone message ends at once");
        List<Consumer<Boolean>> late = new ArrayList<>();
        Case other = new Case();
        other.playing();
        other.player.check(late::add);
        other.player.press(other.second, "b", 0, other.files);
        late.get(0).accept(true);
        check("b".equals(other.player.key()), "an answer about the message before changes nothing");
        Case loading = new Case();
        loading.player.press(loading.first, "a", 0, loading.files);
        loading.player.check(answer -> answer.accept(true));
        check(wiped(loading.files.answer(0)) && loading.out.sounds.isEmpty(), "gone while loading");
    }

    private static void soundTaken() {
        Case c = new Case();
        c.playing();
        c.out.sound().position = 800;
        c.out.lost.run();
        check(c.first.phase == VoicePlayer.PAUSED && !c.out.sound().playing && c.first.position == 800,
                "a call or another app pauses it where it was");
        check(c.out.task == null && !c.out.held, "and nothing runs");
        c.out.busy = true;
        c.player.press(c.first, "a", 0, c.files);
        check(c.first.phase == VoicePlayer.PAUSED && !c.out.sound().playing, "during a call it does not start");
        c.out.busy = false;
        Runnable old = c.out.lost;
        c.player.press(c.second, "b", 0, c.files);
        c.files.answer(1);
        c.out.sound().ready.run();
        old.run();
        check(c.second.phase == VoicePlayer.PLAYING, "a loss reported for the one before changes nothing");
    }

    private static void damagedAndUnavailable() {
        Case c = new Case();
        c.player.press(c.first, "a", 0, c.files);
        byte[] bytes = c.files.answer(0);
        c.out.sound().failed.run();
        check(c.first.phase == VoicePlayer.FAILED && c.out.sound().released && wiped(bytes) && !c.out.held,
                "a damaged file says so, and is let go");
        c.player.seek("a", 0.5f);
        check(c.out.sound().seeks == 0, "a failed one cannot be sought");
        c.player.press(c.first, "a", 0, c.files);
        check(c.first.phase == VoicePlayer.LOADING && c.files.asked.size() == 2, "a press tries again");
        c.files.asked.get(1).accept(null);
        check(c.first.phase == VoicePlayer.FAILED && c.out.sounds.size() == 1, "a file that cannot be had");
        Case refused = new Case();
        refused.player.press(refused.first, "a", 0, refused.files);
        refused.files.answer(0);
        refused.out.sound().refuses = true;
        refused.out.sound().ready.run();
        check(refused.first.phase == VoicePlayer.FAILED && refused.out.task == null, "a player that will not start");
        Case midway = new Case();
        byte[] read = midway.playing();
        midway.out.sound().failed.run();
        check(midway.first.phase == VoicePlayer.FAILED && wiped(read) && midway.out.task == null,
                "damage found while playing");
    }

    private static void seekWhileLoading() {
        Case c = new Case();
        c.player.press(c.first, "a", 8000, c.files);
        c.player.seek("a", 0.25f);
        check(c.first.position == 2000 && c.first.duration == 8000, "the chosen place shows against the stated length");
        c.files.answer(0);
        c.player.seek("a", 0.75f);
        check(c.out.sound().seeks == 0, "nothing is sought before the player is ready");
        c.out.sound().ready.run();
        check(c.out.sound().seeks == 1 && c.out.sound().position == 7500 && c.first.position == 7500,
                "it starts at the last place chosen, of the true length");
        check(c.first.phase == VoicePlayer.PLAYING, "and plays");
    }

    /** A message over the memory limit plays from its file. */
    private static void fromDisk() throws Exception {
        java.io.File file = java.io.File.createTempFile("voice", "");
        try (java.io.RandomAccessFile made = new java.io.RandomAccessFile(file, "rw")) {
            made.setLength(AttachmentInput.LIMIT + 1L);
        }
        MediaData held = MediaData.take(file);
        Case c = new Case();
        c.player.press(c.first, "a", 0, c.files);
        c.files.asked.get(0).accept(held);
        check(c.out.sound().file == held && held.bytes() == null && c.files.cancelled == 0, "played from the file");
        c.out.sound().ready.run();
        check(c.first.phase == VoicePlayer.PLAYING && held.head(1).length == 1, "and held while it plays");
        c.player.stop();
        check(c.out.sound().released && held.head(1).length == 0 && MediaData.held() == 0, "then let go");

        Case waiting = new Case();
        waiting.player.press(waiting.first, "a", 0, waiting.files);
        waiting.player.press(waiting.second, "b", 0, waiting.files);
        check(waiting.files.cancelled == 1, "a download nobody waits for is stopped");
        MediaData late = MediaData.of(new byte[] {4});
        waiting.files.asked.get(0).accept(late);
        check(late.head(1).length == 0 && waiting.out.sounds.isEmpty(), "and what still comes is let go");
        waiting.player.press(waiting.second, "b", 0, waiting.files);
        check(waiting.files.cancelled == 2, "a second press gives the load up");

        com.sun.management.ThreadMXBean threads =
                (com.sun.management.ThreadMXBean) java.lang.management.ManagementFactory.getThreadMXBean();
        long id = Thread.currentThread().getId();
        for (int mb : new int[] {5, 25, 100}) {
            java.io.File large = java.io.File.createTempFile("voice", "");
            try (java.io.RandomAccessFile made = new java.io.RandomAccessFile(large, "rw")) {
                made.setLength(mb * 1_000_000L);
            }
            long before = threads.getThreadAllocatedBytes(id);
            // As a finished download is taken up: within the memory limit it is read, else it stays a file.
            MediaData data = MediaData.adopt(large);
            Case one = new Case();
            one.player.press(one.first, "v", 0, one.files);
            one.files.asked.get(0).accept(data);
            one.out.sound().ready.run();
            one.player.stop();
            long used = threads.getThreadAllocatedBytes(id) - before;
            System.out.println("PEAK java voice " + mb + " MB, take up and play: " + used + " bytes allocated");
            check(mb * 1_000_000L <= AttachmentInput.LIMIT || used < 1 << 20, "not read into memory: " + used);
        }
    }

    private static void speedIsKept() {
        while (VoicePlayer.speed() != 1f) new VoicePlayer(new Outside()).faster();
        Case c = new Case();
        c.playing();
        check(c.out.sound().speed == 1f, "plain speed first");
        c.player.faster();
        check(c.out.sound().speed == 1.5f && c.first.speed == 1.5f, "one and a half, at once");
        c.player.press(c.second, "b", 0, c.files);
        c.files.answer(1);
        c.out.sound().ready.run();
        check(c.out.sound().speed == 1.5f, "the next message keeps it");
        c.player.press(c.second, "b", 0, c.files);
        c.out.sound().speed = 0;
        c.player.faster();
        check(c.second.speed == 2f && c.out.sound().speed == 0 && !c.out.sound().playing,
                "a paused player is not touched: a new speed would start it");
        c.player.press(c.second, "b", 0, c.files);
        check(c.out.sound().speed == 2f, "and takes it when it plays");
        c.player.faster();
        check(VoicePlayer.speed() == 1f, "then back to one");
    }

    private static void lengthsAndBars() {
        check(VoicePlayer.Shape.of(null).bars == null && VoicePlayer.Shape.of(new byte[3]).millis == 0, "nothing stated");
        VoicePlayer.Shape silent = VoicePlayer.Shape.of(new byte[] {0, 0, 0, 7, 0, 0});
        check(silent.millis == 7000 && silent.bars == null, "a length with no sound in its bars gives a plain line");
        byte[] stated = new byte[4 + 64];
        stated[3] = 3;
        for (int i = 0; i < 64; i++) stated[4 + i] = (byte)(i == 63 ? 200 : 50);
        VoicePlayer.Shape shape = VoicePlayer.Shape.of(stated);
        check(shape.millis == 3000 && shape.bars.length == VoicePlayer.BARS, "a fixed number of bars");
        check(shape.bars[0] == 25 && shape.bars[VoicePlayer.BARS - 1] == 100, "scaled to the loudest");
        VoicePlayer.Shape few = VoicePlayer.Shape.of(new byte[] {0, 0, 0, 1, 10, 20});
        check(few.bars.length == VoicePlayer.BARS && few.bars[0] == 50 && few.bars[VoicePlayer.BARS - 1] == 100,
                "fewer stated bars are stretched");
        VoicePlayer.Shape huge = VoicePlayer.Shape.of(new byte[] {(byte)0xff, (byte)0xff, (byte)0xff, (byte)0xff});
        check(huge.millis == 24 * 60 * 60 * 1000, "a silly length is capped");
        check("1:05".equals(VoicePlayer.clock(65_400)) && "0:00".equals(VoicePlayer.clock(-5)), "clock");
    }
}
