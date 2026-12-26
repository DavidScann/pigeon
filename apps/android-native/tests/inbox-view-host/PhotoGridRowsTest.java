package org.messengpui.nativeapp;

import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import org.messengpui.nativeapp.PhotoGridTest.Chat;

/**
 * The grid itself: which messages share a row, which rows keep their shape, what each tile carries and how
 * many views and pictures a chat full of them costs. {@link PhotoGridTest} holds the checks that were true
 * before there was a grid.
 */
public final class PhotoGridRowsTest {
    private static final String THREAD = NativeInboxViewTest.SECOND.threadId;
    private static final String OWNER = "local-owner";
    private static final long MINUTE = 60_000L, SECOND = 1000L;
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    public static void main(String[] args) {
        shapes();
        whatMayNotShare();
        rowsOnScreenKeepTheirShape();
        arrivals();
        unsentAndGoneInAGridOnScreen();
        nothingToSeeBehindThePlus();
        eachTileCarriesItsOwn();
        aSparedNetworkWaitsForATap();
        swipingATileRepliesToIt();
        aSwipeMovesTheWholeBubble();
        aRecycledRowForgets();
        cost();
        sample();
        System.out.println("PASS " + assertions + " photo grid row assertions.");
    }

    // ---- reading the list -----------------------------------------------------------------------

    /** The messages that share the row of this one, oldest first. */
    private static List<String> line(Chat chat, String id) { return chat.h.adapter.keys(chat.at(id)); }

    private static void shape(Chat chat, String why, String... lines) {
        for (String expected : lines) {
            List<String> ids = Arrays.asList(expected.split(" "));
            check(line(chat, ids.get(0)).equals(ids), why + ": " + ids + " share a row, not " + line(chat, ids.get(0)));
        }
    }

    private static View tile(Chat chat, String id) { return chat.parts(id).get(0); }

    private static boolean isTile(Chat chat, String id) {
        return chat.row(id).getTag() instanceof PhotoGridRow;
    }

    private static int column(View tile) { return ((ViewGroup) tile.getParent()).indexOfChild(tile); }

    private static String told(Chat chat, String id) {
        CharSequence words = tile(chat, id).getContentDescription();
        return words == null ? "" : words.toString();
    }

    /** The words shown over a tile, in the order of its views. */
    private static List<String> words(View view) {
        List<String> found = new ArrayList<>();
        if (view.getVisibility() != View.VISIBLE) return found;
        if (view instanceof TextView) {
            String text = ((TextView) view).getText().toString();
            if (!text.isEmpty()) found.add(text);
        }
        if (view instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) view;
            for (int i = 0; i < group.getChildCount(); i++) found.addAll(words(group.getChildAt(i)));
        }
        return found;
    }

    private static Integer mark(View tile) {
        ViewGroup frame = (ViewGroup) tile;
        for (int i = 0; i < frame.getChildCount(); i++) {
            View child = frame.getChildAt(i);
            if (child instanceof StateMark && child.getVisibility() == View.VISIBLE) return ((StateMark) child).state();
        }
        return null;
    }

    private static List<NativeInbox.Message> chat(List<NativeInbox.Message> newest) {
        return PhotoGridTest.all(newest, PhotoGridTest.words("o", 3, 0));
    }

    private static List<NativeInbox.Message> run(int count) {
        return PhotoGridTest.run("p", "peer", count, 1_000_000);
    }

    private static String ids(int from, int to) {
        StringBuilder all = new StringBuilder();
        for (int i = from; i <= to; i++) all.append(i == from ? "p" : " p").append(i);
        return all.toString();
    }

    // ---- shapes ---------------------------------------------------------------------------------

    private static void shapes() {
        String[][] lines = {
                {"p1 p2"}, {"p1 p2 p3"}, {"p1 p2", "p3 p4"}, {"p1 p2", "p3 p4 p5"},
                {"p1 p2", "p3 p4", "p5 p6 p7"}, {"p1 p2", "p3 p4 p5", "p6 p7 p8"},
                {"p1 p2 p3", "p4 p5 p6", "p7 p8 p9"}, {"p1 p2 p3", "p4 p5 p6", ids(7, 10)},
                {"p1 p2 p3", "p4 p5 p6", ids(7, 12)}};
        int[] counts = {2, 3, 4, 5, 7, 8, 9, 10, 12};
        for (int n = 0; n < counts.length; n++) {
            int count = counts[n];
            try (Chat chat = new Chat(PhotoGridTest.page(null, chat(run(count))))) {
                shape(chat, count + " pictures", lines[n]);
                check(chat.h.adapter.getCount() == lines[n].length + 3, count + " pictures take a row a line");
                int width = 0;
                for (String line : lines[n]) {
                    String first = line.split(" ")[0];
                    check(isTile(chat, first), "a grid row");
                    View tile = tile(chat, first);
                    android.view.ViewGroup.LayoutParams size = tile.getLayoutParams();
                    int columns = Math.min(3, line.split(" ").length);
                    check(size.width > 0 && size.width == size.height, "square");
                    // Every line is as wide as the others, to the pixels lost to rounding.
                    int across = size.width * columns + 2 * (columns - 1);
                    check(width == 0 || Math.abs(across - width) < 3, "lines of one width: " + across + " " + width);
                    width = across;
                    ViewGroup strip = (ViewGroup) tile.getParent();
                    for (int i = 0; i < 3; i++) {
                        check(strip.getChildAt(i).getVisibility() == (i < columns ? View.VISIBLE : View.GONE),
                                "no place to spare in " + line);
                    }
                }
                for (int i = 1; i <= Math.min(count, 9); i++) {
                    check(told(chat, "p" + i).startsWith("Photo " + i + " of " + count + ". peer"),
                            told(chat, "p" + i));
                }
                if (count > 9) {
                    check(words(tile(chat, "p9")).contains("+" + (count - 8)), "p9 says how many more: "
                            + words(tile(chat, "p9")));
                    check(told(chat, "p9").contains((count - 9) + " more not shown"), told(chat, "p9"));
                } else {
                    check(words(tile(chat, "p" + count)).stream().noneMatch(text -> text.startsWith("+")),
                            "nothing hidden");
                }
            }
        }
        List<NativeInbox.Message> mixed = PhotoGridTest.replaced(run(5), "p3",
                row -> PhotoGridTest.video("p3", "peer", row.timestampMs));
        try (Chat chat = new Chat(PhotoGridTest.page(null, chat(mixed)))) {
            shape(chat, "a video among photos", "p1 p2", "p3 p4 p5");
            check(told(chat, "p3").startsWith("Video 3 of 5"), told(chat, "p3"));
            check(told(chat, "p4").startsWith("Photo 4 of 5"), told(chat, "p4"));
        }
    }

    // ---- what is not grouped --------------------------------------------------------------------

    private static void alone(List<NativeInbox.Message> newestFirst, String why) {
        try (Chat chat = new Chat(PhotoGridTest.page(null, chat(newestFirst)))) {
            for (NativeInbox.Message message : newestFirst) {
                check(line(chat, message.id).size() == 1, why + ": " + message.id + " " + line(chat, message.id));
                check(!isTile(chat, message.id), why + ": " + message.id + " keeps its own kind of row");
            }
        }
    }

    private static void whatMayNotShare() {
        NativeInbox.Message a = PhotoGridTest.photo("a", "peer", 1_000_000);
        NativeInbox.Message b = PhotoGridTest.photo("b", "peer", 1_002_000);
        alone(Arrays.asList(b, PhotoGridTest.said("s", "peer", 1_001_000), a), "words between");
        alone(Arrays.asList(PhotoGridTest.photo("b", "other", 1_002_000), a), "another sender");
        alone(Arrays.asList(PhotoGridTest.photo("b", "peer", a.timestampMs + PhotoRuns.JOIN_MS), a), "far apart");
        alone(Arrays.asList(new NativeInbox.Message("b", THREAD, "peer", "a caption", 1_002_000,
                NativeInbox.KIND_IMAGE), a), "words with it");
        alone(Arrays.asList(new NativeInbox.Message("b", THREAD, "peer", "", 1_002_000, null, null, null, false, -1,
                null, false, NativeInbox.KIND_IMAGE, false, false, null,
                NativeInboxCompose.Reply.from(PhotoGridTest.said("z", "peer", 1))), a), "an answer");
        alone(Arrays.asList(new NativeInbox.Message("b", THREAD, "peer", "", 1_002_000, NativeInbox.KIND_STICKER), a),
                "a sticker");
        alone(Arrays.asList(new NativeInbox.Message("b", THREAD, "peer", "", 1_002_000, NativeInbox.KIND_DOCUMENT), a),
                "a file");
        alone(Arrays.asList(PhotoGridTest.unsent(b), a), "unsent");
        alone(Arrays.asList(b, new NativeInbox.Message("e", THREAD, "peer", "something happened", 1_001_000,
                NativeInbox.KIND_EVENT), a), "a line about the chat");
        Chat.stamps = row -> row.id.equals("b") ? 3 : 1;
        try {
            alone(Arrays.asList(b, a), "several files in one message");
        } finally {
            Chat.stamps = row -> 0;
        }
        try (Chat chat = new Chat(PhotoGridTest.page(null, chat(Arrays.asList(
                PhotoGridTest.photo("b", "peer", a.timestampMs + PhotoRuns.JOIN_MS - 1), a))))) {
            shape(chat, "just in time", "a b");
        }
    }

    // ---- rows on screen -------------------------------------------------------------------------

    private static void rowsOnScreenKeepTheirShape() {
        List<NativeInbox.Message> whole = run(5);
        List<NativeInbox.Message> after = PhotoGridTest.words("t", 20, 2_000_000);
        for (String held : new String[] {"p4", "t1"}) {
            try (Chat chat = new Chat(PhotoGridTest.page("older", PhotoGridTest.all(after, whole.subList(0, 2))))) {
                chat.scrollTo(held, 0);
                shape(chat, "the newest page", "p4 p5");
                chat.h.complete(THREAD, "older",
                        PhotoGridTest.page(null, PhotoGridTest.all(whole.subList(2, 5), PhotoGridTest.words("o", 3, 0))));
                chat.settle();
                if (held.equals("p4")) {
                    shape(chat, "read across the page", "p4 p5", "p1 p2 p3");
                    check(column(tile(chat, "p4")) == 0 && column(tile(chat, "p5")) == 1, "where they were");
                } else {
                    shape(chat, "not on screen", "p1 p2", "p3 p4 p5");
                }
                check(told(chat, "p4").startsWith("Photo 4 of 5"), "one bubble all the same: " + told(chat, "p4"));
            }
        }
        // A row on screen below the first one is held too.
        List<NativeInbox.Message> rows = PhotoGridTest.all(PhotoGridTest.words("t", 3, 2_000_000), run(3),
                PhotoGridTest.words("o", 30, -40 * MINUTE));
        for (int screen : new int[] {3, 1}) {
            try (Chat chat = new Chat(PhotoGridTest.page(null, rows))) {
                chat.h.rows.showRowsForTest(screen);
                chat.scrollTo("o29", 0);
                check(!chat.atEnd(), "away from the end");
                chat.now(PhotoGridTest.replaced(rows, "p2", PhotoGridTest::unsent), null);
                if (screen == 3) shape(chat, "third row on screen", "p1 p2 p3");
                else shape(chat, "off screen", "p1", "p2", "p3");
            }
        }
    }

    // ---- arrivals -------------------------------------------------------------------------------

    private static void arrivals() {
        List<NativeInbox.Message> o = PhotoGridTest.words("o", 30, 0);
        NativeInbox.Message p1 = PhotoGridTest.photo("p1", "peer", 2_000_000);
        NativeInbox.Message p2 = PhotoGridTest.photo("p2", "peer", 2_001_000);
        try (Chat chat = new Chat(PhotoGridTest.page(null, PhotoGridTest.all(Arrays.asList(p1), o)))) {
            check(chat.atEnd() && !isTile(chat, "p1"), "one picture, its own row");
            chat.now(PhotoGridTest.all(Arrays.asList(p2, p1), o), null);
            shape(chat, "the next one arrives under the reader's eyes", "p1 p2");
            check(chat.atEnd(), "still at the end");
            NativeInbox.Message late = PhotoGridTest.photo("p9", "peer", p2.timestampMs + PhotoRuns.JOIN_MS);
            chat.now(PhotoGridTest.all(Arrays.asList(late, p2, p1), o), null);
            shape(chat, "too late to join", "p1 p2", "p9");
        }
        // A reader at the end of a run that was split over two pages.
        List<NativeInbox.Message> five = run(5);
        NativeInbox.Message sixth = PhotoGridTest.photo("p6", "peer", 1_006_000);
        for (boolean picture : new boolean[] {false, true}) {
            try (Chat chat = new Chat(PhotoGridTest.page("older", five.subList(0, 2)))) {
                chat.h.complete(THREAD, "older", PhotoGridTest.page(null, five.subList(2, 5)));
                chat.settle();
                shape(chat, "as it was read", "p4 p5", "p1 p2 p3");
                check(chat.atEnd(), "at the end");
                NativeInbox.Message next = picture ? sixth : PhotoGridTest.said("s", "peer", 1_006_000);
                chat.h.rows.showRowsForTest(2);
                chat.now(PhotoGridTest.all(Collections.singletonList(next), five), null);
                if (picture) shape(chat, "a picture joins and the run is laid out again", "p1 p2 p3", "p4 p5 p6");
                else shape(chat, "words move nothing", "p4 p5", "p1 p2 p3", "s");
                check(chat.atEnd(), "still at the end");
            }
        }
        try (Chat chat = new Chat(PhotoGridTest.page(null,
                PhotoGridTest.all(Arrays.asList(PhotoGridTest.said("s", "peer", 3_000_000), p1), o)))) {
            chat.scrollTo("p1", 0);
            check(!chat.atEnd(), "reading above the end");
            chat.now(PhotoGridTest.all(Arrays.asList(PhotoGridTest.said("s", "peer", 3_000_000), p2, p1), o), null);
            shape(chat, "the picture being read keeps its row", "p1", "p2");
            check(!isTile(chat, "p1"), "and its size");
        }
    }

    // ---- unsent and gone ------------------------------------------------------------------------

    private static void unsentAndGoneInAGridOnScreen() {
        List<NativeInbox.Message> three = run(3);
        List<NativeInbox.Message> rows = PhotoGridTest.all(PhotoGridTest.words("t", 20, 2_000_000), three,
                PhotoGridTest.words("o", 3, 0));
        for (String held : new String[] {"p1", "t18"}) {
            try (Chat chat = new Chat(PhotoGridTest.page(null, rows))) {
                chat.scrollTo(held, -10);
                chat.now(PhotoGridTest.replaced(rows, "p2", PhotoGridTest::unsent), null);
                if (!held.equals("p1")) {
                    shape(chat, "off screen the run splits", "p1", "p2", "p3");
                    continue;
                }
                shape(chat, "the line stands as it did", "p1 p2 p3");
                View gone = tile(chat, "p2");
                check(column(gone) == 1, "in its place");
                check(words(gone).size() == 1 && words(gone).get(0).contains("unsent"), "which says so: " + words(gone));
                check(told(chat, "p2").contains("unsent"), told(chat, "p2"));
                check(!gone.performClick() && !gone.performLongClick(), "and does nothing");
                check(tile(chat, "p3").performClick(), "its neighbour still does");
                check(chat.opened.equals(Collections.singletonList("p3")), "for itself: " + chat.opened);
            }
            try (Chat chat = new Chat(PhotoGridTest.page(null, rows))) {
                chat.scrollTo(held, -10);
                chat.now(PhotoGridTest.without(rows, "p2"), null);
                if (!held.equals("p1")) continue;
                shape(chat, "nothing moves into the place of one that is gone", "p1 p3");
                check(column(tile(chat, "p1")) == 0 && column(tile(chat, "p3")) == 2, "where they were");
                View empty = ((ViewGroup) tile(chat, "p1").getParent()).getChildAt(1);
                check(empty.getVisibility() == View.INVISIBLE && !empty.performClick() && !empty.performLongClick(),
                        "an empty place");
            }
        }
        // A press on a row bound before the chat was read again does nothing.
        try (Chat chat = new Chat(PhotoGridTest.page(null, rows))) {
            View old = tile(chat, "p3");
            chat.now(PhotoGridTest.replaced(rows, "p1", row -> PhotoGridTest.reacted(row, "❤️ 1")), null);
            old.performClick();
            old.performLongClick();
            check(chat.opened.isEmpty() && chat.h.overlay() == null, "nothing happens: " + chat.opened);
        }
    }

    // ---- behind the plus ------------------------------------------------------------------------

    private static NativeInbox.Message pinned(NativeInbox.Message of) {
        NativeInbox.Message copy = PhotoGridTest.photo(of.id, of.senderId, of.timestampMs);
        copy.pinned = true;
        return copy;
    }

    private static void nothingToSeeBehindThePlus() {
        List<NativeInbox.Message> twelve = run(12);
        List<NativeInbox.Message> rows = PhotoGridTest.all(PhotoGridTest.words("t", 20, 2_000_000), twelve,
                PhotoGridTest.words("o", 3, 0));
        String[] open = {"p1 p2 p3", "p4 p5 p6", "p7 p8 p9", "p10 p11 p12"};
        try (Chat chat = new Chat(PhotoGridTest.page(null,
                PhotoGridTest.replaced(rows, "p11", row -> PhotoGridTest.reacted(row, "❤️ 1"))))) {
            shape(chat, "a reaction is shown, not counted", open);
            check(words(tile(chat, "p11")).contains("❤️ 1"), "on its picture");
        }
        try (Chat chat = new Chat(PhotoGridTest.page(null, PhotoGridTest.replaced(rows, "p12", row -> pinned(row))))) {
            shape(chat, "so is a pin", open);
            check(words(tile(chat, "p12")).contains("Pinned") && told(chat, "p12").contains("Pinned"), "on its picture");
        }
        try (Chat chat = new Chat(PhotoGridTest.page(null, rows))) {
            shape(chat, "nothing to show", "p1 p2 p3", "p4 p5 p6", ids(7, 12));
            chat.scrollTo("t18", 0);
            chat.showInChat.accept(twelve.get(1)); // p11, which is behind the plus.
            chat.h.drain();
            shape(chat, "a jump brings it out", open);
            check(chat.h.rows.glidedToForTest() == chat.at("p11"), "and goes to it");
            check(chat.lit("p11") && !chat.lit("p9") && !chat.lit("p10") && !chat.lit("p12"), "lit on its own");
        }
        try (Chat chat = new Chat(PhotoGridTest.page(null, rows))) {
            chat.scrollTo("p7", 0);
            chat.now(PhotoGridTest.replaced(rows, "p4", row -> PhotoGridTest.reacted(row, "😮 1")), null);
            shape(chat, "the grid on screen stays as it is", "p1 p2 p3", "p4 p5 p6", ids(7, 12));
        }
    }

    // ---- one tile, one message ------------------------------------------------------------------

    private static void aSparedNetworkWaitsForATap() {
        try (Chat chat = new Chat(PhotoGridTest.page(null, chat(run(12))))) {
            check(!told(chat, "p1").contains("Tap to load"), "nothing waits while the network is free");
            chat.sparing = true;
            chat.h.adapter.notifyDataSetChanged();
            chat.settle();
            check(told(chat, "p1").startsWith("Photo 1 of 12") && told(chat, "p1").contains(". Tap to load"),
                    told(chat, "p1"));
            tile(chat, "p1").performClick();
            check(chat.loaded.equals(Collections.singletonList("p1")) && chat.opened.isEmpty(),
                    "the first tap loads that picture alone: " + chat.loaded + chat.opened);
            check(chat.asked.get(chat.asked.size() - 1)[1].equals("p1"), "and asks for it again");
            check(!told(chat, "p1").contains("Tap to load") && told(chat, "p2").contains("Tap to load"),
                    "only the one tapped stops waiting");
            tile(chat, "p1").performClick();
            check(chat.opened.equals(Collections.singletonList("p1")), "the next tap opens it: " + chat.opened);
            check(!told(chat, "p9").contains("Tap to load"), told(chat, "p9"));
            tile(chat, "p9").performClick();
            check(chat.opened.equals(Arrays.asList("p1", "p9")) && chat.loaded.size() == 1,
                    "the plus opens the rest at once");
        }
    }

    private static void eachTileCarriesItsOwn() {
        List<NativeInbox.Message> mine = PhotoGridTest.run("p", OWNER, 3, 1_000_000);
        NativeInbox.Message delivered = PhotoGridTest.photo("p2", OWNER, mine.get(1).timestampMs);
        delivered.delivered = true;
        List<NativeInbox.Message> rows = chat(Arrays.asList(mine.get(0), delivered, mine.get(2)));
        try (Chat chat = new Chat(PhotoGridTest.page(null, rows))) {
            shape(chat, "our own", "p1 p2 p3");
            check(Integer.valueOf(StateMark.SENT).equals(mark(tile(chat, "p3"))), "the newest is only sent");
            check(mark(tile(chat, "p2")) == null && mark(tile(chat, "p1")) == null, "and speaks for them all");
            check(told(chat, "p2").startsWith("Photo 2 of 3. You") && told(chat, "p2").endsWith("Delivered"),
                    told(chat, "p2"));
            check(!told(chat, "p3").contains("Delivered"), told(chat, "p3"));
        }
        try (Chat chat = new Chat(PhotoGridTest.page(null, chat(PhotoGridTest.run("p", OWNER, 12, 1_000_000))))) {
            check(Integer.valueOf(StateMark.SENT).equals(mark(tile(chat, "p9"))),
                    "the mark of the newest behind the plus is on the tile that stands for it");
        }
        List<NativeInbox.Message> five = run(5);
        NativeInbox.Message answered = PhotoGridTest.answer("q", 9_000_000, five.get(2)); // p3
        try (Chat chat = new Chat(PhotoGridTest.page(null, PhotoGridTest.all(Collections.singletonList(answered),
                PhotoGridTest.replaced(five, "p3", row -> PhotoGridTest.reacted(row, "❤️ 1")),
                PhotoGridTest.words("o", 3, 0))))) {
            for (int i = 1; i <= 5; i++) {
                check(words(tile(chat, "p" + i)).contains("❤️ 1") == (i == 3), "the reaction is on p3 alone");
                check(told(chat, "p" + i).contains("Reactions: ❤️ 1") == (i == 3), told(chat, "p" + i));
            }
            ViewGroup frame = (ViewGroup) tile(chat, "p3");
            check(frame.getChildAt(frame.getChildCount() - 1).performClick(), "the reaction can be pressed");
            check(chat.reactors.equals(Collections.singletonList("p3")), "for its own message: " + chat.reactors);
            chat.quote("q");
            check(chat.lit("p3"), "the quoted picture is lit");
            for (int i = 1; i <= 5; i++) if (i != 3) check(!chat.lit("p" + i), "p" + i + " is not");
        }
    }

    // ---- swipe to reply -------------------------------------------------------------------------

    private static void drag(View strip, float x, float toward) {
        strip.dispatchTouchEvent(new MotionEvent(MotionEvent.ACTION_DOWN, x, 40, 0, 1));
        strip.dispatchTouchEvent(new MotionEvent(MotionEvent.ACTION_MOVE, x + toward, 40, 40, 1));
        strip.dispatchTouchEvent(new MotionEvent(MotionEvent.ACTION_UP, x + toward, 40, 80, 1));
    }

    private static void swipingATileRepliesToIt() {
        for (String sender : new String[] {"peer", OWNER}) {
            for (int direction : new int[] {0, View.LAYOUT_DIRECTION_RTL}) {
                float away = (sender.equals(OWNER) ? -1 : 1) * (direction == View.LAYOUT_DIRECTION_RTL ? -1 : 1);
                for (int target = 1; target <= 3; target++) {
                    for (boolean toReply : new boolean[] {true, false}) {
                        List<NativeInbox.Message> rows = chat(PhotoGridTest.run("p", sender, 3, 1_000_000));
                        try (Chat chat = new Chat(PhotoGridTest.page(null, rows))) {
                            LinkedRow row = new LinkedRow(chat, direction);
                            drag(row.strip, row.middle(target), (toReply ? away : -away) * 80);
                            chat.settle();
                            String drag = sender + ", direction " + direction + ", p" + target;
                            // A word sent now says whether there is a reply to send it to.
                            check(reply(chat) == toReply, drag + (toReply ? " opens" : " opens no") + " reply: "
                                    + chat.session.sent);
                            if (toReply) {
                                check(chat.session.sent.get(0).contains("|p" + target + "|"),
                                        "to the picture dragged: " + chat.session.sent);
                            }
                            if (toReply) android.animation.ValueAnimator.lastForTest.advanceForTest(1);
                            check(row.strip.getTranslationX() == 0, "which goes back");
                        }
                    }
                }
            }
        }
    }

    /** Five pictures are two lines, a row each, and a sixth of somebody else stands under them. */
    private static void aSwipeMovesTheWholeBubble() {
        List<NativeInbox.Message> rows = chat(PhotoGridTest.run("p", "peer", 5, 1_000_000));
        try (Chat chat = new Chat(PhotoGridTest.page(null, rows))) {
            ViewGroup first = (ViewGroup) tile(chat, "p1").getParent(), second = (ViewGroup) tile(chat, "p5").getParent();
            check(first != second, "two lines");
            android.widget.LinearLayout list = new android.widget.LinearLayout(new android.content.Context());
            for (ViewGroup strip : new ViewGroup[] {first, second}) {
                View line = (View) strip.getParent();
                if (line.getParent() instanceof ViewGroup) ((ViewGroup) line.getParent()).removeView(line);
                list.addView(line);
            }
            View other = new View(new android.content.Context());
            list.addView(other);
            for (int i = 0; i < second.getChildCount(); i++) second.getChildAt(i).layout(i * 80, 0, i * 80 + 78, 78);
            second.dispatchTouchEvent(new MotionEvent(MotionEvent.ACTION_DOWN, 40, 40, 0, 1));
            second.dispatchTouchEvent(new MotionEvent(MotionEvent.ACTION_MOVE, 90, 40, 40, 1));
            check(second.getTranslationX() == 50 && first.getTranslationX() == 50, "both lines move: " + first.getTranslationX());
            check(other.getTranslationX() == 0 && second.getChildAt(0).getTranslationX() == 0, "nothing else does");
            second.dispatchTouchEvent(new MotionEvent(MotionEvent.ACTION_CANCEL, 90, 40, 80, 1));
            android.animation.ValueAnimator.lastForTest.advanceForTest(1);
            check(second.getTranslationX() == 0 && first.getTranslationX() == 0, "and both go back");
        }
    }

    /** The tiles of the one grid row, laid side by side as Android would. */
    private static final class LinkedRow {
        final ViewGroup strip;

        LinkedRow(Chat chat, int direction) {
            strip = (ViewGroup) tile(chat, "p1").getParent();
            strip.setLayoutDirection(direction);
            for (int i = 0; i < 3; i++) {
                int column = direction == View.LAYOUT_DIRECTION_RTL ? 2 - i : i;
                strip.getChildAt(i).layout(column * 80, 0, column * 80 + 78, 78);
            }
        }

        float middle(int target) { return strip.getChildAt(target - 1).getLeft() + 39; }
    }

    /** Sends a word and says whether it went as a reply. */
    private static boolean reply(Chat chat) {
        input(chat.h.rootView).setText("about that one");
        check(button(chat.h.rootView, "Send").performClick(), "sent");
        chat.settle();
        check(chat.session.sent.size() == 1, "one message: " + chat.session.sent);
        return chat.session.sent.get(0).contains("|reply|");
    }

    private static android.widget.EditText input(View view) {
        if (view.getVisibility() != View.VISIBLE) return null;
        if (view instanceof android.widget.EditText && ((TextView) view).getText().length() == 0) {
            return (android.widget.EditText) view;
        }
        if (!(view instanceof ViewGroup)) return null;
        ViewGroup group = (ViewGroup) view;
        for (int i = 0; i < group.getChildCount(); i++) {
            android.widget.EditText found = input(group.getChildAt(i));
            if (found != null) return found;
        }
        return null;
    }

    private static TextView button(View view, String label) {
        if (view instanceof TextView && label.contentEquals(((TextView) view).getText())) return (TextView) view;
        if (!(view instanceof ViewGroup)) return null;
        ViewGroup group = (ViewGroup) view;
        for (int i = 0; i < group.getChildCount(); i++) {
            TextView found = button(group.getChildAt(i), label);
            if (found != null) return found;
        }
        return null;
    }

    // ---- recycling ------------------------------------------------------------------------------

    private static void aRecycledRowForgets() {
        List<NativeInbox.Message> rows = PhotoGridTest.all(PhotoGridTest.run("q", "peer", 2, 5_000_000),
                PhotoGridTest.words("t", 2, 2_000_000),
                PhotoGridTest.replaced(run(3), "p3", row -> PhotoGridTest.reacted(pinned(row), "❤️ 1")),
                PhotoGridTest.words("o", 3, 0));
        try (Chat chat = new Chat(PhotoGridTest.page(null, rows))) {
            View used = chat.h.row(chat.at("p1"), null);
            View again = chat.h.row(chat.at("q1"), (android.widget.LinearLayout) used);
            check(again == used, "the row is used again");
            ViewGroup strip = (ViewGroup) ((ViewGroup) again).getChildAt(2);
            View spare = strip.getChildAt(2);
            check(spare.getVisibility() == View.GONE && spare.getContentDescription() == null
                    && !spare.performClick() && !spare.performLongClick(), "the third place is empty");
            for (int i = 0; i < 2; i++) {
                View tile = strip.getChildAt(i);
                check(tile.getContentDescription().toString().startsWith("Photo " + (i + 1) + " of 2"),
                        tile.getContentDescription().toString());
                check(words(tile).isEmpty(), "nothing left over: " + words(tile));
                check(tile.performClick(), "q" + (i + 1));
            }
            check(chat.opened.equals(Arrays.asList("q1", "q2")), "its own messages: " + chat.opened);
        }
    }

    // ---- cost -----------------------------------------------------------------------------------

    private static int views(View view) {
        int count = 1;
        if (view instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) view;
            for (int i = 0; i < group.getChildCount(); i++) count += views(group.getChildAt(i));
        }
        return count;
    }

    /** Every row of the list built once: {rows, views, pictures asked for, widest box asked for}. */
    private static int[] built(List<NativeInbox.Message> newestFirst, boolean grid) {
        // Two files a message keeps every picture in a row of its own, as before there was a grid.
        Chat.stamps = row -> grid ? 0 : 2;
        try (Chat chat = new Chat(PhotoGridTest.page(null, newestFirst))) {
            chat.asked.clear();
            int views = 0;
            for (int i = 0; i < chat.h.adapter.getCount(); i++) views += views(chat.h.row(i, null));
            int widest = 0;
            for (Object[] asked : chat.asked) widest = Math.max(widest, (Integer) asked[2]);
            return new int[] {chat.h.adapter.getCount(), views, chat.asked.size(), widest};
        } finally {
            Chat.stamps = row -> 0;
        }
    }

    private static void cost() {
        // Two hundred pictures in runs of every size up to nine, the senders taking turns.
        List<NativeInbox.Message> mixed = new ArrayList<>(), one = run(200);
        for (int sent = 0, size = 1; sent < 200; size = size % 9 + 1) {
            int count = Math.min(size, 200 - sent);
            mixed.addAll(0, PhotoGridTest.run("r" + sent + "-", sent / 7 % 2 == 0 ? "peer" : OWNER, count,
                    1_000_000 + sent * MINUTE));
            sent += count;
        }
        List<List<NativeInbox.Message>> chats = Arrays.asList(mixed, one);
        String[] names = {"runs of one to nine", "one run"};
        for (int i = 0; i < chats.size(); i++) {
            int[] before = built(chats.get(i), false), after = built(chats.get(i), true);
            System.out.println("200 pictures, " + names[i] + ": rows " + before[0] + " -> " + after[0] + ", views "
                    + before[1] + " -> " + after[1] + ", pictures asked for " + before[2] + " -> " + after[2]
                    + ", widest box " + before[3] + " -> " + after[3] + " px");
            check(before[0] == 200 && before[2] == 200, "a row and a picture each before");
            check(after[0] < before[0], "fewer rows");
            check(after[2] <= before[2], "no more pictures asked for");
            check(after[1] <= before[1], "no more views: " + before[1] + " -> " + after[1]);
            check(after[3] <= before[3], "none larger");
        }
        try (Chat chat = new Chat(PhotoGridTest.page(null, mixed))) {
            for (int i = 0; i < chat.h.adapter.getCount(); i++) {
                chat.asked.clear();
                android.widget.LinearLayout row = chat.h.row(i, null);
                if (!(row.getTag() instanceof PhotoGridRow)) continue;
                for (Object[] asked : chat.asked) {
                    View frame = (View) ((View) asked[0]).getParent();
                    check((Integer) asked[2] == frame.getLayoutParams().width, "decoded for the tile's own size");
                    check(asked[0] instanceof PhotoRuns.Cell, "into a tile");
                }
            }
        }
    }

    /** What a row of its own decodes: the first halving whose longer side fits. */
    private static int rowSample(int width, int height, int edge) {
        int size = 1;
        while (Math.max(width, height) / size > edge) size *= 2;
        return size;
    }

    private static void sample() {
        for (int width : new int[] {1, 90, 320, 721, 1080, 2048, 4032, 12000, 32768}) {
            for (int height : new int[] {1, 90, 320, 721, 1080, 2048, 3024, 12000, 32768}) {
                for (int tile : new int[] {84, 173, 260, 390, 779}) {
                    for (int edge : new int[] {ChatMediaEdges.THUMBNAIL, ChatMediaEdges.PREVIEW}) {
                        int size = PhotoRuns.sample(width, height, tile, edge);
                        check(size >= rowSample(width, height, edge), "never more than a row decodes: " + width
                                + "x" + height + " for " + tile);
                        check(Integer.bitCount(size) == 1, "a halving");
                        check(Math.min(width, height) / (size * 2) < tile, "no more than the tile needs: " + width
                                + "x" + height + " for " + tile + " " + size);
                        // Sharp where the row's own limit allows it.
                        check(size == rowSample(width, height, edge) || Math.min(width, height) / size >= tile,
                                "enough pixels for the tile: " + width + "x" + height + " for " + tile + " " + size);
                    }
                }
            }
        }
    }

    /** {@link ChatMedia}'s limits, which needs Android to load. */
    private static final class ChatMediaEdges {
        static final int THUMBNAIL = 320, PREVIEW = 720;
    }
}
