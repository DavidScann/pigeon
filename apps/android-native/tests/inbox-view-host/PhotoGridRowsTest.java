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
 * Pictures sent together: which messages share a row, how the cards lie, what each carries and how many views
 * and pictures a chat full of them costs. {@link PhotoGridTest} holds the checks that were true
 * before there was a grid.
 */
public final class PhotoGridRowsTest {
    private static final String THREAD = NativeInboxViewTest.SECOND.threadId;
    private static final String OWNER = "local-owner";
    private static final long MINUTE = 60_000L;
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    public static void main(String[] args) {
        howTheyLie();
        whatMayNotShare();
        withoutASet();
        arrivals();
        onTheirWayTheyLieAsTheyWill();
        unsentAndGone();
        theFrontSpeaksForThePile();
        eachTileCarriesItsOwn();
        aSparedNetworkWaitsForATap();
        swipingATileRepliesToIt();
        aSwipeOnAPileAnswersItsFront();
        aRecycledRowForgets();
        oneMessageOfSeveral();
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

    /** A message of an ordinary chat holds all its pictures. They lie the same way, in the message's own row. */
    private static void oneMessageOfSeveral() {
        for (int count = 2; count <= 5; count++) {
            int holds = count;
            Chat.stamps = row -> row.id.equals("p2") ? holds : 1;
            Chat.several = true;
            try (Chat chat = new Chat(PhotoGridTest.page(null, chat(PhotoGridTest.run("p", "peer", 2, 1_000_000))))) {
                check(!isTile(chat, "p2"), "it keeps a row of its own");
                List<View> parts = chat.parts("p2");
                ViewGroup grid = (ViewGroup) parts.get(0);
                List<String> tiles = new ArrayList<>();
                List<View> cards = new ArrayList<>();
                for (int i = 0; i < grid.getChildCount(); i++) if (grid.getChildAt(i) instanceof ViewGroup)
                    for (View card : cards(grid.getChildAt(i))) {
                        cards.add(card);
                        if (card.getContentDescription() != null) tiles.add(card.getContentDescription().toString());
                    }
                check(cards.size() == Math.min(count, PhotoRuns.PILE), count + " pictures are cards: " + cards.size());
                check(tiles.get(0).startsWith(count > PhotoRuns.SPREAD ? count + " photos" : "Photo 1 of " + count), tiles.get(0));
                check(!words(chat.row("p2")).toString().contains("attachments"), "nothing is left to choose from a list");
                cards.get(0).performClick();
                if (count > PhotoRuns.SPREAD) check(chat.piled.size() == count, "a pile opens as a page");
                else check(chat.opened.equals(Arrays.asList("p2#70")), "a tap opens that picture");
            } finally {
                Chat.stamps = row -> 0;
                Chat.several = false;
            }
        }
    }

    // ---- shapes ---------------------------------------------------------------------------------

    private static android.widget.FrameLayout.LayoutParams at(View tile) {
        return (android.widget.FrameLayout.LayoutParams) tile.getLayoutParams();
    }

    private static List<View> cards(View strip) {
        List<View> found = new ArrayList<>();
        // The one in front is drawn last.
        for (int i = ((ViewGroup) strip).getChildCount() - 1; i >= 0; i--) {
            View card = ((ViewGroup) strip).getChildAt(i);
            if (card.getVisibility() == View.VISIBLE) found.add(card);
        }
        return found;
    }

    private static void howTheyLie() {
        for (String sender : new String[] {"peer", OWNER}) {
            for (int count = 2; count <= 12; count++) {
                String why = count + " of " + sender;
                try (Chat chat = new Chat(PhotoGridTest.page(null,
                        chat(PhotoGridTest.run("p", sender, count, 1_000_000))))) {
                    shape(chat, why, ids(1, count));
                    check(chat.h.adapter.getCount() == 4 && isTile(chat, "p1"), "one row");
                    if (count > 3) {
                        check(tile(chat, "p" + count) instanceof ViewGroup && cards(tile(chat, "p" + count)).size() == 4,
                                "a pile is held as one");
                        List<View> cards = cards(tile(chat, "p1"));
                        check(cards.size() == 4, "four can be seen of " + why);
                        for (int i = 0; i < 4; i++) {
                            check((cards.get(i).getRotation() == 0) == (i == 0), "only the front one lies straight");
                            check((cards.get(i).getContentDescription() != null) == (i == 0), "and is the one read out");
                        }
                        check(cards.get(0).getContentDescription().toString().startsWith(count + " photos. "),
                                cards.get(0).getContentDescription().toString());
                        cards.get(count % 4).performClick();
                        check(chat.opened.isEmpty() && String.join(" ", chat.piled).equals(ids(1, count)),
                                "a tap anywhere opens them all in order: " + chat.piled);
                        continue;
                    }
                    int own = sender.equals(OWNER) ? 1 : 0, before = -1;
                    for (int i = 1; i <= count; i++) {
                        View card = tile(chat, "p" + i);
                        check(at(card).width > 0 && at(card).width == at(card).height && card.getRotation() == 0, "square");
                        check(at(card).topMargin > before, "one under the other");
                        before = at(card).topMargin;
                        // The last is at the edge, the one before steps aside, and so on.
                        check((at(card).getMarginStart() > 0 ? 1 : 0) == ((count - i) % 2 == 0 ? own : 1 - own),
                                why + ": p" + i + " at " + at(card).getMarginStart());
                        check(told(chat, "p" + i).startsWith("Photo " + i + " of " + count + ". "), told(chat, "p" + i));
                    }
                    View first = tile(chat, "p1");
                    check(cards((View) first.getParent()).get(0) == first, "the first lies on top");
                }
            }
        }
        List<NativeInbox.Message> mixed = PhotoGridTest.replaced(run(5), "p3",
                row -> PhotoGridTest.after(PhotoGridTest.video("p3", "peer", row.timestampMs), row, 0));
        try (Chat chat = new Chat(PhotoGridTest.page(null, chat(mixed)))) {
            shape(chat, "a video among photos", ids(1, 5));
            check(cards(tile(chat, "p1")).get(0).getContentDescription().toString().startsWith("5 photos and videos"), "said");
        }
        // Stamped alike, they are kept in any order; the set knows theirs.
        List<NativeInbox.Message> shuffled = new ArrayList<>(run(3));
        Collections.swap(shuffled, 0, 2);
        try (Chat chat = new Chat(PhotoGridTest.page(null, chat(shuffled)))) {
            shape(chat, "in the order they were picked", "p1 p2 p3");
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
        a.set = "SET";
        NativeInbox.Message b = PhotoGridTest.after(PhotoGridTest.photo("b", "peer", 1_002_000), a, 1);
        alone(Arrays.asList(b, PhotoGridTest.said("s", "peer", 1_001_000), a), "words between");
        alone(Arrays.asList(PhotoGridTest.after(PhotoGridTest.photo("b", "other", 1_002_000), a, 1), a), "another sender");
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
        try (Chat chat = new Chat(PhotoGridTest.page(null, chat(Arrays.asList(b, a))))) {
            shape(chat, "sent together, however long it took", "a b");
        }
    }

    /** What was saved before a set was kept, and pictures sent one after the other. */
    private static void withoutASet() {
        NativeInbox.Message a = PhotoGridTest.photo("a", "peer", 1_000_000);
        alone(Arrays.asList(PhotoGridTest.photo("b", "peer", 1_001_014), a), "sent one after the other");
        alone(Arrays.asList(PhotoGridTest.photo("b", "peer", a.timestampMs + PhotoRuns.TOGETHER_MS), a), "too far apart");
        try (Chat chat = new Chat(PhotoGridTest.page(null, chat(Arrays.asList(
                PhotoGridTest.photo("b", "peer", 1_000_002), a))))) {
            shape(chat, "stamped at once", "a b");
        }
        NativeInbox.Message other = PhotoGridTest.photo("b", "peer", 1_000_001), third = PhotoGridTest.photo("c", "peer", 1_000_002);
        other.set = "ONE";
        third.set = "TWO";
        alone(Arrays.asList(third, other, a), "two sets and none");
    }

    // ---- arrivals -------------------------------------------------------------------------------

    private static void arrivals() {
        List<NativeInbox.Message> o = PhotoGridTest.words("o", 30, 0);
        List<NativeInbox.Message> five = run(5);
        try (Chat chat = new Chat(PhotoGridTest.page(null, PhotoGridTest.all(five.subList(4, 5), o)))) {
            check(chat.atEnd() && !isTile(chat, "p1"), "one picture, its own row");
            for (int i = 2; i <= 5; i++) {
                chat.now(PhotoGridTest.all(five.subList(5 - i, 5), o), null);
                shape(chat, "the next one arrives", ids(1, i));
                check(chat.atEnd(), "still at the end");
            }
        }
        try (Chat chat = new Chat(PhotoGridTest.page("older", five.subList(0, 2)))) {
            chat.h.complete(THREAD, "older", PhotoGridTest.page(null, five.subList(2, 5)));
            chat.settle();
            shape(chat, "read in two pages", ids(1, 5));
        }
    }

    /** From the press on, and as one after the other is saved, nothing moves. */
    private static void onTheirWayTheyLieAsTheyWill() {
        for (int count : new int[] {3, 5}) {
            NativeSendFlow flow = ConversationLookTest.accepting(new java.util.HashMap<>());
            int[] stopped = {0};
            for (int i = 0; i < count; i++) {
                String place = "SET-p1000000 " + count + " " + i;
                flow.make("thread", NativeSendFlow.Thing.PHOTO, "", null, new android.graphics.drawable.GradientDrawable(),
                        new NativeSendFlow.Trip() {
                            @Override public float done() { return .5f; }
                            @Override public boolean stoppable() { return true; }
                            @Override public void stop() { stopped[0]++; }
                            @Override public void again(NativeSendFlow.Waiting row) {}
                            @Override public void over() {}
                            @Override public String set() { return place; }
                        });
            }
            List<NativeSendFlow.Waiting> way = flow.waiting(id -> false);
            List<NativeInbox.Message> mine = PhotoGridTest.run("p", OWNER, count, 1_000_000);
            String lies = null;
            for (int saved = 0; saved <= count; saved++) {
                try (Chat chat = new Chat(PhotoGridTest.page(null, chat(mine.subList(count - saved, count))))) {
                    chat.h.adapter.waiting(way.subList(saved, count));
                    check(chat.h.adapter.getCount() == 4, "one row with " + saved + " of " + count + " saved");
                    ViewGroup strip = (ViewGroup) chat.h.row(3, null).getChildAt(2);
                    List<View> cards = cards(strip);
                    check(cards.size() == Math.min(4, count), "every card is there");
                    StringBuilder now = new StringBuilder();
                    for (View card : cards) now.append(at(card).topMargin).append(' ').append(at(card).getMarginStart()).append(' ')
                            .append(card.getRotation()).append(' ');
                    check(lies == null || lies.contentEquals(now), "none moves: " + lies + " and " + now);
                    lies = now.toString();
                    String told = cards.get(0).getContentDescription().toString();
                    if (count == 3) check(told.startsWith("Photo 1 of 3. You. " + (saved == 0 ? "Sending" : "Sent")), told);
                    if (saved == 0) {
                        ViewGroup front = (ViewGroup) cards.get(0);
                        for (int i = 0; i < front.getChildCount(); i++)
                            if (front.getChildAt(i) instanceof SendRing) front.getChildAt(i).performClick();
                        check(stopped[0] == 1, "its ring takes it back");
                    }
                    check(Integer.valueOf(saved == count ? StateMark.SENT : StateMark.SENDING).equals(
                            mark(cards.get(count == 3 ? 2 : 0))), "the mark is for the last one");
                }
            }
        }
    }

    // ---- unsent and gone ------------------------------------------------------------------------

    private static void unsentAndGone() {
        List<NativeInbox.Message> three = run(3);
        List<NativeInbox.Message> rows = PhotoGridTest.all(PhotoGridTest.words("t", 20, 2_000_000), three,
                PhotoGridTest.words("o", 3, 0));
        try (Chat chat = new Chat(PhotoGridTest.page(null, rows))) {
            chat.scrollTo("p1", -10);
            chat.now(PhotoGridTest.replaced(rows, "p2", PhotoGridTest::unsent), null);
            shape(chat, "each on its own", "p1", "p2", "p3");
            chat.now(PhotoGridTest.without(rows, "p2"), null);
            shape(chat, "the others close up", "p1 p3");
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

    // ---- a pile ---------------------------------------------------------------------------------

    private static NativeInbox.Message pinned(NativeInbox.Message of) {
        NativeInbox.Message copy = PhotoGridTest.after(PhotoGridTest.photo(of.id, of.senderId, of.timestampMs), of, 0);
        copy.pinned = true;
        return copy;
    }

    private static void theFrontSpeaksForThePile() {
        List<NativeInbox.Message> rows = PhotoGridTest.all(PhotoGridTest.words("t", 20, 2_000_000),
                PhotoGridTest.replaced(PhotoGridTest.replaced(run(12), "p11", row -> PhotoGridTest.reacted(row, "❤️ 1")),
                        "p12", row -> pinned(row)), PhotoGridTest.words("o", 3, 0));
        try (Chat chat = new Chat(PhotoGridTest.page(null, rows))) {
            View front = cards(tile(chat, "p1")).get(0);
            check(words(front).contains("❤️ 1") && words(front).contains("Pinned"), "what is on any of them: " + words(front));
            ViewGroup frame = (ViewGroup) front;
            for (int i = 0; i < frame.getChildCount(); i++) {
                View child = frame.getChildAt(i);
                if (child instanceof TextView && "❤️ 1".contentEquals(((TextView) child).getText())) child.performClick();
            }
            check(chat.reactors.equals(Collections.singletonList("p11")), "for its own message: " + chat.reactors);
            chat.scrollTo("t18", 0);
            chat.showInChat.accept(rows.get(21)); // p11
            chat.h.drain();
            check(chat.h.rows.glidedToForTest() == chat.at("p11") && cards(tile(chat, "p1")).get(0).getForeground() != null,
                    "a jump goes to the pile it is in and lights it");
            check(front.performLongClick() || cards(tile(chat, "p1")).get(0).performLongClick(), "it can be held");
            chat.h.tap("❤️");
            check(chat.session.sent.equals(Collections.singletonList(THREAD + "|react|p1|❤️")),
                    "which is for the front one: " + chat.session.sent);
        }
    }

    // ---- one tile, one message ------------------------------------------------------------------

    private static void aSparedNetworkWaitsForATap() {
        try (Chat chat = new Chat(PhotoGridTest.page(null, chat(run(3))))) {
            check(!told(chat, "p1").contains("Tap to load"), "nothing waits while the network is free");
            chat.sparing = true;
            chat.h.adapter.notifyDataSetChanged();
            chat.settle();
            check(told(chat, "p1").startsWith("Photo 1 of 3") && told(chat, "p1").contains(". Tap to load"),
                    told(chat, "p1"));
            tile(chat, "p1").performClick();
            check(chat.loaded.equals(Collections.singletonList("p1")) && chat.opened.isEmpty(),
                    "the first tap loads that picture alone: " + chat.loaded + chat.opened);
            check(chat.asked.get(chat.asked.size() - 1)[1].equals("p1"), "and asks for it again");
            check(!told(chat, "p1").contains("Tap to load") && told(chat, "p2").contains("Tap to load"),
                    "only the one tapped stops waiting");
            tile(chat, "p1").performClick();
            check(chat.opened.equals(Collections.singletonList("p1")), "the next tap opens it: " + chat.opened);
        }
        try (Chat chat = new Chat(PhotoGridTest.page(null, chat(run(12))))) {
            chat.sparing = true;
            cards(tile(chat, "p1")).get(0).performClick();
            check(chat.loaded.isEmpty() && chat.piled.size() == 12, "a pile opens its page at once");
        }
    }

    private static void eachTileCarriesItsOwn() {
        List<NativeInbox.Message> mine = PhotoGridTest.run("p", OWNER, 3, 1_000_000);
        NativeInbox.Message delivered = PhotoGridTest.after(PhotoGridTest.photo("p2", OWNER, mine.get(1).timestampMs),
                mine.get(1), 0);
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
            check(Integer.valueOf(StateMark.SENT).equals(mark(cards(tile(chat, "p1")).get(0))),
                    "the mark of the newest is on the front of the pile");
        }
        List<NativeInbox.Message> five = run(3);
        NativeInbox.Message answered = PhotoGridTest.answer("q", 9_000_000, five.get(0)); // p3
        try (Chat chat = new Chat(PhotoGridTest.page(null, PhotoGridTest.all(Collections.singletonList(answered),
                PhotoGridTest.replaced(five, "p3", row -> PhotoGridTest.reacted(row, "❤️ 1")),
                PhotoGridTest.words("o", 3, 0))))) {
            for (int i = 1; i <= 3; i++) {
                check(words(tile(chat, "p" + i)).contains("❤️ 1") == (i == 3), "the reaction is on p3 alone");
                check(told(chat, "p" + i).contains("Reactions: ❤️ 1") == (i == 3), told(chat, "p" + i));
            }
            ViewGroup frame = (ViewGroup) tile(chat, "p3");
            check(frame.getChildAt(frame.getChildCount() - 1).performClick(), "the reaction can be pressed");
            check(chat.reactors.equals(Collections.singletonList("p3")), "for its own message: " + chat.reactors);
            chat.quote("q");
            check(chat.lit("p3"), "the quoted picture is lit");
            for (int i = 1; i <= 3; i++) if (i != 3) check(!chat.lit("p" + i), "p" + i + " is not");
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

    private static void aSwipeOnAPileAnswersItsFront() {
        try (Chat chat = new Chat(PhotoGridTest.page(null, chat(run(5))))) {
            View strip = tile(chat, "p1");
            strip.dispatchTouchEvent(new MotionEvent(MotionEvent.ACTION_DOWN, 3, 4, 0, 1));
            strip.dispatchTouchEvent(new MotionEvent(MotionEvent.ACTION_MOVE, 53, 4, 40, 1));
            check(strip.getTranslationX() == 50, "all of it moves: " + strip.getTranslationX());
            strip.dispatchTouchEvent(new MotionEvent(MotionEvent.ACTION_MOVE, 83, 4, 60, 1));
            strip.dispatchTouchEvent(new MotionEvent(MotionEvent.ACTION_UP, 83, 4, 80, 1));
            chat.settle();
            check(reply(chat) && chat.session.sent.get(0).contains("|p1|"), "to the front one: " + chat.session.sent);
            android.animation.ValueAnimator.lastForTest.advanceForTest(1);
            check(strip.getTranslationX() == 0, "and goes back");
        }
    }

    /** The tiles of the one grid row, laid side by side. */
    private static final class LinkedRow {
        final ViewGroup strip;

        LinkedRow(Chat chat, int direction) {
            strip = (ViewGroup) tile(chat, "p1").getParent();
            strip.setLayoutDirection(direction);
            for (int i = 0; i < 3; i++) cards(strip).get(i).layout(i * 80, 0, i * 80 + 78, 78);
        }

        float middle(int target) { return cards(strip).get(target - 1).getLeft() + 39; }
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
            View spare = strip.getChildAt(1);
            check(spare.getVisibility() == View.GONE && spare.getContentDescription() == null
                    && !spare.performClick() && !spare.performLongClick(), "the third place is empty");
            for (int i = 0; i < 2; i++) {
                View tile = cards(strip).get(i);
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
