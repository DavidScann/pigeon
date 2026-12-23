package org.messengpui.nativeapp;

import java.util.ArrayDeque;

/** What was taken out of a message goes when the message does, once, also with no screen left. */
public final class MessageGoneTest {
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    private static final ArrayDeque<Runnable> worker = new ArrayDeque<>(), main = new ArrayDeque<>();

    private static void run() {
        while (!worker.isEmpty() || !main.isEmpty()) {
            if (!worker.isEmpty()) worker.remove().run();
            else main.remove().run();
        }
    }

    private static void changed() {
        NativeInbox.Changes.publish("/inbox", "me");
        run();
    }

    public static void main(String[] args) throws Exception {
        boolean[] there = {true};
        int[] looked = {0}, gone = {0};
        MessageGone watch = MessageGone.watch("/inbox", "me", () -> {
            looked[0]++;
            return there[0];
        }, worker::add, main::add, () -> gone[0]++);
        run();
        check(looked[0] == 1 && gone[0] == 0 && MessageGone.running() == 1, "looked at once, and it is there");
        System.gc();
        Thread.sleep(50);
        changed();
        check(looked[0] == 2 && gone[0] == 0, "looked at again after a change, however long no screen held it");
        NativeInbox.Changes.publish("/inbox", "someone else");
        check(worker.isEmpty(), "another account's changes are not its business");
        there[0] = false;
        NativeInbox.Changes.publish("/inbox", "me");
        NativeInbox.Changes.publish("/inbox", "me");
        run();
        check(gone[0] == 1 && MessageGone.running() == 0, "gone once, though two changes said so");
        changed();
        check(gone[0] == 1 && looked[0] == 4, "and no longer looked at");

        // Already gone when the watch starts, as when it was unsent while the copy was written.
        MessageGone.watch("/inbox", "me", () -> false, worker::add, main::add, () -> gone[0]++);
        run();
        check(gone[0] == 2 && MessageGone.running() == 0, "noticed at once");

        MessageGone stopped = MessageGone.watch("/inbox", "me", () -> there[0], worker::add, main::add,
                () -> gone[0]++);
        NativeInbox.Changes.publish("/inbox", "me");
        stopped.stop();
        run();
        check(gone[0] == 2 && MessageGone.running() == 0, "a watch that was stopped does nothing");

        there[0] = true;
        MessageGone unreadable = MessageGone.watch("/inbox", "me", () -> {
            if (there[0]) throw new IllegalStateException();
            return false;
        }, worker::add, main::add, () -> gone[0]++);
        run();
        check(gone[0] == 2, "a failed look erases nothing");
        there[0] = false;
        changed();
        check(gone[0] == 3, "and the next one asks again");
        unreadable.stop();

        // The copy another app reads: only the one of the message that went is dropped.
        ShareOut out = new ShareOut();
        java.io.File directory = java.nio.file.Files.createTempDirectory("share-gone").toFile();
        ShareOut.Live first = out.publish(directory, new byte[] {1}, "a", "text/plain", 0);
        ShareOut.Live second = out.publish(directory, new byte[] {2}, "b", "text/plain", 0);
        check(!out.holds(first.token) && out.holds(second.token) && !first.file.exists(), "a newer share replaces it");
        out.erase(directory);
        check(!second.file.exists() && !out.holds(second.token), "and erasing leaves no file");
        System.out.println("MessageGoneTest: " + assertions + " assertions passed");
    }
}
