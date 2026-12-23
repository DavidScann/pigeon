package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;

/** When the sticker search sends its words, and how the lists of packs and stickers are paged. Made-up words. */
public final class StickerPickerTest {
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    /** A clock that runs only when told to. */
    private static final class Clock implements SearchPause.Clock {
        Runnable task;
        long delay;

        @Override public void later(Runnable next, long after) {
            task = next;
            delay = after;
        }
        @Override public void cancel(Runnable old) { if (task == old) task = null; }

        boolean run() {
            if (task == null) return false;
            Runnable due = task;
            task = null;
            due.run();
            return true;
        }
    }

    private static void wordsAreSentOnSubmitOrAfterAPause() {
        Clock clock = new Clock();
        List<String> sent = new ArrayList<>();
        SearchPause pause = new SearchPause(clock, sent::add);
        check(clock.task == null && sent.isEmpty(), "opening the search sends nothing");
        pause.typed("c");
        check(!clock.run() && sent.isEmpty(), "one letter waits for more");
        pause.typed("ca");
        check(sent.isEmpty() && clock.delay == SearchPause.PAUSE_MS, "nothing goes while typing");
        pause.typed("cat ");
        check(clock.run() && sent.size() == 1 && sent.get(0).equals("cat"), "once typing stops, once");
        pause.typed("cat");
        clock.run();
        pause.submitted(" cat");
        check(sent.size() == 1, "the same words are not sent twice");
        pause.typed("cats");
        pause.submitted("cats");
        check(sent.size() == 2 && !clock.run() && sent.size() == 2, "submitting sends now and not again");
        pause.submitted("x");
        check(sent.size() == 3, "one letter can be submitted");
        pause.submitted("   ");
        check(sent.size() == 3, "blank words are never sent");
        pause.failed("x");
        pause.submitted("x");
        check(sent.size() == 4, "a search that failed can be asked again");
        pause.failed("cats");
        pause.submitted("x");
        check(sent.size() == 4, "an older failure says nothing of the newest");
        pause.typed("dogs");
        pause.typed("d");
        check(!clock.run(), "deleting cancels what was waiting");
        pause.typed("dogs");
        pause.close();
        check(!clock.run() && sent.size() == 4, "nothing goes after the search closed");
        pause.typed("fish");
        pause.submitted("fish");
        check(!clock.run() && sent.size() == 4, "nor anything typed late");
    }

    private static void listsArePaged() {
        StickerList list = new StickerList();
        check(list.ask(true) == 0, "no next page before a first one");
        int first = list.ask(false);
        check(first != 0 && list.busy() && list.ask(false) == 0 && list.ask(true) == 0, "one read at a time");
        check(list.answer(first, new String[]{ "1", "10\tone", "11\t", "bad", "x\ty", "0\tzero", null }, true),
                "answered");
        check(list.items.size() == 2 && list.items.get(0).id == 10 && list.items.get(1).name.isEmpty()
                && list.more() && !list.busy(), "whole lines only");
        check(!list.answer(first, new String[]{ "0", "12\ttwice" }, true) && list.items.size() == 2,
                "one answer for one read");
        int next = list.ask(true);
        check(list.answer(next, null, true) && list.failed() && list.items.size() == 2 && list.more(),
                "a failed page keeps what is shown, and can be asked again");
        next = list.ask(true);
        check(!list.failed(), "asked again");
        list.answer(next, new String[]{ "1", "10\tagain", "12\tthree" }, true);
        check(list.items.size() == 3 && list.more(), "no sticker twice");
        next = list.ask(true);
        list.answer(next, new String[]{ "1", "12\tthree" }, true);
        check(!list.more() && list.ask(true) == 0, "a page that adds nothing ends the list");

        int search = list.ask(false);
        check(list.items.isEmpty(), "a new list starts empty");
        list.reset();
        int newer = list.ask(false);
        check(!list.answer(search, new String[]{ "20\tstale" }, false) && list.items.isEmpty() && list.busy(),
                "an answer to older words is dropped");
        list.answer(newer, new String[]{ "21\tfresh" }, false);
        check(list.items.size() == 1 && !list.more(), "search results have no further page");

        int big = list.ask(false);
        String[] lines = new String[StickerList.MOST + 20];
        lines[0] = "1";
        for (int i = 1; i < lines.length; i++) lines[i] = i + "\tn";
        list.answer(big, lines, true);
        check(list.items.size() == StickerList.MOST && !list.more(), "bounded");
    }

    private static void picturesWaitWhileTheNetworkIsSpared() {
        check(StickerList.waits(true, false, false), "held back until tapped");
        check(!StickerList.waits(true, false, true), "fetched once tapped");
        check(!StickerList.waits(true, true, false), "one already held shows");
        check(!StickerList.waits(false, false, false), "nothing waits otherwise");
    }

    public static void main(String[] args) {
        wordsAreSentOnSubmitOrAfterAPause();
        listsArePaged();
        picturesWaitWhileTheNetworkIsSpared();
        System.out.println("StickerPickerTest: " + assertions + " checks");
    }
}
