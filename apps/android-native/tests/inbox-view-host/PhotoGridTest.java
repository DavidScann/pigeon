package org.messengpui.nativeapp;

import android.view.View;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

/**
 * A run of pictures in a signed-in chat: what the reader is looking at when pages arrive, a picture is unsent
 * or a run grows, jumping and coming back, and that every message is still its own.
 *
 * <p>Nothing here names a list row by its number. A row is found by the message in it, so the same checks
 * hold whether a message has a row to itself or shares one.
 */
public final class PhotoGridTest {
    private static final String THREAD = NativeInboxViewTest.SECOND.threadId;
    private static final String OLDER = "older", OLDEST = "oldest";
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    public static void main(String[] args) {
        olderPageCompletesARunAtTheTop();
        theEndsOfARunAreUnsent();
        aMessageVanishesFromARun();
        aPictureJoinsFurtherUp();
        aPictureJoinsAtTheEnd();
        aReactionArrivesOnAPicture();
        jumpingAcrossASplitRun();
        everyPictureIsItsOwnMessage();
        firstUnreadSplitsAPhotoRun();
        System.out.println("PASS " + assertions + " photo grid assertions.");
    }

    private static void firstUnreadSplitsAPhotoRun() {
        List<PhotoRuns.Line> lines = PhotoRuns.arrange(run("p", "peer", 16, 100), m -> true, "p12");
        check(lines.size() == 2 && lines.get(0).size() == 11 && lines.get(1).size() == 5
                && lines.get(1).ids[0].equals("p12"), "a divider is never inside a pile");
    }

    // ---- messages -------------------------------------------------------------------------------

    static NativeInbox.Message photo(String id, String sender, long at) {
        return new NativeInbox.Message(id, THREAD, sender, "", at, NativeInbox.KIND_IMAGE);
    }

    static NativeInbox.Message video(String id, String sender, long at) {
        return new NativeInbox.Message(id, THREAD, sender, "", at, NativeInbox.KIND_VIDEO);
    }

    static NativeInbox.Message said(String id, String sender, long at) {
        return new NativeInbox.Message(id, THREAD, sender, "words " + id, at);
    }

    /** In the same set as another, {@code by} places after it. */
    static NativeInbox.Message after(NativeInbox.Message row, NativeInbox.Message of, int by) {
        row.set = of.set;
        row.setIndex = of.setIndex + by;
        return row;
    }

    static NativeInbox.Message unsent(NativeInbox.Message of) {
        return new NativeInbox.Message(of.id, THREAD, of.senderId, "", of.timestampMs, null, null, null, false, -1,
                null, false, of.kind, false, true, null, null);
    }

    static NativeInbox.Message reacted(NativeInbox.Message of, String reactions) {
        return after(new NativeInbox.Message(of.id, THREAD, of.senderId, of.body, of.timestampMs, null, null, null, false,
                -1, null, false, of.kind, false, false, reactions, null), of, 0);
    }

    static NativeInbox.Message answer(String id, long at, NativeInbox.Message to) {
        return new NativeInbox.Message(id, THREAD, "peer", "words " + id, at, null, null, null, false, -1, null,
                false, NativeInbox.KIND_TEXT, false, false, null, NativeInboxCompose.Reply.from(to));
    }

    private static final long MINUTE = 60_000L;

    /** {@code count} photos sent together, newest first: p{count} down to p1, from {@code base}. */
    static List<NativeInbox.Message> run(String name, String sender, int count, long base) {
        List<NativeInbox.Message> rows = new ArrayList<>();
        for (int i = count; i >= 1; i--) {
            NativeInbox.Message row = photo(name + i, sender, base + i);
            row.set = "SET-" + name + base;
            row.setIndex = i - 1;
            rows.add(row);
        }
        return rows;
    }

    /** {@code count} texts a minute apart, newest first. */
    static List<NativeInbox.Message> words(String name, int count, long base) {
        List<NativeInbox.Message> rows = new ArrayList<>();
        for (int i = count; i >= 1; i--) rows.add(said(name + i, "peer", base + i * MINUTE));
        return rows;
    }

    @SafeVarargs static List<NativeInbox.Message> all(List<NativeInbox.Message>... parts) {
        List<NativeInbox.Message> rows = new ArrayList<>();
        for (List<NativeInbox.Message> part : parts) rows.addAll(part);
        return rows;
    }

    static List<NativeInbox.Message> replaced(List<NativeInbox.Message> rows, String id,
            java.util.function.UnaryOperator<NativeInbox.Message> change) {
        List<NativeInbox.Message> next = new ArrayList<>();
        for (NativeInbox.Message row : rows) next.add(row.id.equals(id) ? change.apply(row) : row);
        return next;
    }

    static List<NativeInbox.Message> without(List<NativeInbox.Message> rows, String id) {
        List<NativeInbox.Message> next = new ArrayList<>();
        for (NativeInbox.Message row : rows) if (!row.id.equals(id)) next.add(row);
        return next;
    }

    static NativeInbox.Page page(String older, List<NativeInbox.Message> newestFirst) {
        return new NativeInbox.Page(newestFirst.toArray(new NativeInbox.Message[0]), older, null, 0);
    }

    // ---- the chat -------------------------------------------------------------------------------

    /** A signed-in chat, open for sending, with its newest page read. */
    static final class Chat implements AutoCloseable {
        final NativeInboxViewTest.ScriptedSender session = new NativeInboxViewTest.ScriptedSender();
        /** The messages a tap opened in the viewer. */
        final List<String> opened = new ArrayList<>();
        /** The messages of the last page of a pile. */
        final List<String> piled = new ArrayList<>();
        /** Every picture asked for: the view, the message and the widest box wanted. */
        final List<Object[]> asked = new ArrayList<>();
        Consumer<NativeInbox.Message> showInChat;
        /** The messages whose list of reactions was asked for. */
        final List<String> reactors = new ArrayList<>();
        final NativeInboxViewTest.Inbox h;
        /** What the session says of a message's files, for the next chat. */
        static java.util.function.ToLongFunction<NativeInbox.Message> stamps = row -> 0;
        /** Whether those files are all pictures, for the next chat. */
        static boolean several;
        /** Whether the network is spared, and the pictures asked for by a tap since. */
        boolean sparing;
        final List<String> loaded = new ArrayList<>();

        Chat(NativeInbox.Page newest) {
            NativeInboxViewTest.senderForNext = session;
            NativeInboxViewTest.featuresForNext = new NativeInboxView.Features() {
                public void avatar(TextView view, String thread) {}
                public void openMedia(NativeInbox.Message row) { opened.add(row.whole == null ? row.id : row.id + "#" + row.part); }
                public void openSet(List<NativeInbox.Message> set) {
                    piled.clear();
                    for (NativeInbox.Message row : set) piled.add(row.id);
                }
                public void pick(String thread, NativeSendBar bar) {}
                public int accent(String thread) { return Palette.LIGHT.outgoing; }
                public void details(String thread, Runnable refresh, Runnable search) {}
                public void dispose() {}
                public boolean preview(ImageView view, NativeInbox.Message row, int maxWidthPx, long stamp) {
                    if (row.unsent || row.kind != NativeInbox.KIND_IMAGE && row.kind != NativeInbox.KIND_VIDEO) return false;
                    asked.add(new Object[] {view, row.id, maxWidthPx});
                    view.setVisibility(View.VISIBLE);
                    return true;
                }
                public void jumps(Consumer<NativeInbox.Message> value) { showInChat = value; }
                public long mediaStamp(NativeInbox.Message row) { return stamps.applyAsLong(row); }
                public List<NativeInbox.Message> pieces(NativeInbox.Message row) {
                    List<NativeInbox.Message> pieces = new ArrayList<>();
                    for (int i = 0; several && i < stamps.applyAsLong(row); i++) pieces.add(row.piece(70 + i, NativeInbox.KIND_IMAGE, i));
                    return pieces;
                }
                public void showReactions(NativeInbox.Message row) { reactors.add(row.id); }
                public boolean waitsForTap(ImageView view) {
                    for (int i = asked.size() - 1; i >= 0; i--)
                        if (asked.get(i)[0] == view) return sparing && !loaded.contains((String) asked.get(i)[1]);
                    return false;
                }
                public void loadNow(NativeInbox.Message row) { loaded.add(row.id); }
            };
            try {
                h = new NativeInboxViewTest.Inbox();
                h.complete(null, null, NativeInboxViewTest.page(null, NativeInboxViewTest.SECOND));
                h.row(0, null).performClick();
                h.drain();
                h.complete(THREAD, null, newest);
            } finally {
                NativeInboxViewTest.senderForNext = null;
                NativeInboxViewTest.featuresForNext = null;
            }
            session.checks.remove(0).accept(NativeSendFlow.Kind.PLAIN);
            settle();
        }

        void settle() {
            h.drain();
            h.rows.runPosted();
            h.drain();
        }

        NativeInboxController.State state() { return h.controller.state(); }

        int at(String id) {
            int position = h.adapter.find(id);
            check(position >= 0, id + " is in the list");
            return position;
        }

        LinearLayout row(String id) { return h.row(at(id), null); }

        /** How far below the top of the list the first row on screen starts. */
        int top() { return h.rows.getChildAt(0).getTop() - h.rows.getListPaddingTop(); }

        /** The reader puts the row of this message {@code top} below the top of the screen. */
        void scrollTo(String id, int top) {
            h.rows.setSelectionFromTop(at(id), top);
            settle();
        }

        /** The message's row is the first on screen, {@code top} below its edge. */
        void held(String id, int top, String why) {
            check(at(id) == h.rows.getFirstVisiblePosition() && top() == top, why + ": " + id + " at " + top
                    + ", but it is row " + at(id) + " and row " + h.rows.getFirstVisiblePosition() + " is at " + top());
        }

        /** The parts of a row that are this message: what a long press lifts. */
        List<View> parts(String id) {
            List<View> parts = h.adapter.heldParts(row(id), id);
            check(parts != null && !parts.isEmpty(), id + " has something of its own to hold");
            return parts;
        }

        boolean lit(String id) {
            LinearLayout row = row(id);
            if (row.getBackgroundColor() == Palette.LIGHT.selection) return true;
            List<View> parts = h.adapter.heldParts(row, id);
            if (parts == null) return false;
            for (View part : parts) {
                if (part.getForeground() != null) return true;
                // Of a pile the front card.
                android.view.ViewGroup group = part instanceof android.view.ViewGroup ? (android.view.ViewGroup) part : null;
                for (int i = 0; group != null && i < group.getChildCount(); i++)
                    if (group.getChildAt(i) instanceof android.widget.FrameLayout && group.getChildAt(i).getForeground() != null) return true;
            }
            return false;
        }

        void quote(String id) {
            check(((TextView) row(id).getChildAt(2)).performClick(), "the quote of " + id + " can be pressed");
            h.drain();
        }

        /** The chat is read again: its newest page is now this one. */
        void now(List<NativeInbox.Message> newestFirst, String older) {
            NativeInbox.Changes.publish("/fixture/inbox.sqlite", "local-owner");
            h.drain();
            h.complete(THREAD, null, page(older, newestFirst));
            settle();
        }

        boolean atEnd() { return h.rows.getLastVisiblePosition() == h.adapter.getCount() - 1; }

        @Override public void close() { h.close(); }
    }

    // ---- paging ---------------------------------------------------------------------------------

    /** The newest page holds the end of a run of five, the older one its start. */
    private static void olderPageCompletesARunAtTheTop() {
        List<NativeInbox.Message> whole = run("p", "peer", 5, 1_000_000);
        List<NativeInbox.Message> after = words("t", 20, 2_000_000);
        List<NativeInbox.Message> before = words("o", 3, 0);
        String[] held = {"p4", "p5", "t1", "p4", "t1"};
        int[] tops = {0, -30, 12, -50, 0};
        for (int i = 0; i < held.length; i++) {
            try (Chat chat = new Chat(page(OLDER, all(after, whole.subList(0, 2))))) {
                // Near the top of what is loaded, so that older rows are asked for.
                chat.scrollTo(held[i], tops[i]);
                chat.held(held[i], tops[i], "scrolled");
                chat.h.complete(THREAD, OLDER, page(null, all(whole.subList(2, 5), before)));
                chat.settle();
                chat.held(held[i], tops[i], "an older page arrived");
                for (NativeInbox.Message row : whole) check(chat.at(row.id) >= 0, row.id + " is there");
                check(chat.at("p1") <= chat.at("p3") && chat.at("p3") <= chat.at("p4")
                        && chat.at("p4") <= chat.at("p5") && chat.at("o3") < chat.at("p1")
                        && chat.at("p5") < chat.at("t1"), "in their order");
            }
        }
    }

    // ---- unsent and removed ---------------------------------------------------------------------

    private static final List<NativeInbox.Message> AFTER = words("t", 20, 2_000_000);
    private static final List<NativeInbox.Message> BEFORE = words("o", 3, 0);

    private static void theEndsOfARunAreUnsent() {
        List<NativeInbox.Message> five = run("p", "peer", 5, 1_000_000);
        List<NativeInbox.Message> rows = all(AFTER, five, BEFORE);
        for (String gone : new String[] {"p1", "p5", "p3"}) {
            for (String held : new String[] {"p1", "p3", "p5", "o3", "t1", "o1"}) {
                try (Chat chat = new Chat(page(null, rows))) {
                    chat.scrollTo(held, -20);
                    chat.now(replaced(rows, gone, PhotoGridTest::unsent), null);
                    // A set that comes apart is as many rows: the first of them takes its place.
                    chat.held(held.startsWith("p") ? "p1" : held, -20, gone + " unsent while " + held + " is read");
                    for (NativeInbox.Message row : five) check(chat.at(row.id) >= 0, row.id + " is there");
                }
            }
        }
        try (Chat chat = new Chat(page(null, all(five, BEFORE)))) {
            check(chat.atEnd(), "a chat opens at its end");
            chat.now(all(replaced(five, "p5", PhotoGridTest::unsent), BEFORE), null);
            check(chat.atEnd(), "and stays there when the newest picture is unsent");
        }
    }

    /** A disappearing message leaves no line behind. */
    private static void aMessageVanishesFromARun() {
        List<NativeInbox.Message> five = run("p", "peer", 5, 1_000_000);
        List<NativeInbox.Message> rows = all(AFTER, five, BEFORE);
        for (String gone : new String[] {"p1", "p5"}) {
            for (String held : new String[] {"p3", "o3", "t1"}) {
                try (Chat chat = new Chat(page(null, rows))) {
                    chat.scrollTo(held, -20);
                    chat.now(without(rows, gone), null);
                    check(chat.h.adapter.find(gone) < 0, gone + " is gone");
                    chat.held(held, -20, gone + " vanished while " + held + " is read");
                }
            }
        }
    }

    // ---- arrivals -------------------------------------------------------------------------------

    private static void aPictureJoinsFurtherUp() {
        List<NativeInbox.Message> three = run("p", "peer", 3, 1_000_000);
        List<NativeInbox.Message> rows = all(three, BEFORE, words("z", 20, -10 * 20 * MINUTE));
        NativeInbox.Message fourth = after(photo("p4", "peer", 1_000_004), three.get(0), 1);
        for (String held : new String[] {"o1", "z20", "z19"}) {
            try (Chat chat = new Chat(page(null, rows))) {
                chat.scrollTo(held, -15);
                chat.now(all(java.util.Collections.singletonList(fourth), rows), null);
                chat.held(held, -15, "a picture arrived below");
                check(chat.at("p4") >= chat.at("p3"), "and is there");
            }
        }
    }

    private static void aPictureJoinsAtTheEnd() {
        List<NativeInbox.Message> three = run("p", "peer", 3, 1_000_000), rows = all(three, BEFORE);
        try (Chat chat = new Chat(page(null, rows))) {
            check(chat.atEnd(), "at the end");
            chat.now(all(java.util.Collections.singletonList(after(photo("p4", "peer", 1_000_004), three.get(0), 1)), rows), null);
            check(chat.atEnd() && chat.at("p4") == chat.h.adapter.getCount() - 1, "and stays at it");
        }
    }

    private static void aReactionArrivesOnAPicture() {
        List<NativeInbox.Message> five = run("p", "peer", 5, 1_000_000);
        List<NativeInbox.Message> rows = all(AFTER, five, BEFORE);
        for (String held : new String[] {"p1", "p5", "o3"}) {
            try (Chat chat = new Chat(page(null, rows))) {
                chat.scrollTo(held, -20);
                chat.now(replaced(rows, "p3", row -> reacted(row, "❤️ 1")), null);
                chat.held(held, -20, "a reaction on p3");
            }
        }
    }

    // ---- jumping --------------------------------------------------------------------------------

    private static void jumpingAcrossASplitRun() {
        List<NativeInbox.Message> five = run("p", "peer", 5, 1_000_000);
        List<NativeInbox.Message> words = words("t", 20, 2_000_000);
        List<NativeInbox.Message> loaded = new ArrayList<>();
        loaded.add(answer("q", 9_000_000, five.get(3))); // Quotes p2, which is not loaded.
        loaded.addAll(words);
        loaded.addAll(five.subList(0, 2));
        try (Chat chat = new Chat(page(OLDER, loaded))) {
            chat.scrollTo("t15", -10);
            chat.quote("q");
            check(chat.state().selectedMessageId.equals("p2"), "a window for a picture that is not loaded");
            chat.h.complete(THREAD, null, new NativeInbox.Page(new NativeInbox.Message[] {
                    five.get(3), five.get(4)}, null, "newer", 0));
            chat.settle();
            chat.h.complete(THREAD, "newer", new NativeInbox.Page(
                    all(words, five.subList(0, 3)).toArray(new NativeInbox.Message[0]), null, "newest", 0));
            chat.settle();
            check(chat.lit("p2"), "the picture jumped to is lit");
            chat.h.view.back();
            chat.settle();
            check(chat.state().selectedMessageId == null, "back in the chat");
            chat.held("t15", -10, "where the reader was");
        }
        try (Chat chat = new Chat(page(null, all(AFTER, five, BEFORE)))) {
            chat.scrollTo("t18", 0);
            chat.showInChat.accept(five.get(3));
            chat.h.drain();
            check(chat.h.rows.glidedToForTest() == chat.at("p2"), "scrolled to the loaded picture");
            check(chat.lit("p2") && !chat.lit("o3") && !chat.lit("t1"), "which is lit");
            chat.settle();
            check(chat.h.worker.isEmpty(), "without a read");
        }
    }

    // ---- one message, one set of actions --------------------------------------------------------

    private static void everyPictureIsItsOwnMessage() {
        List<NativeInbox.Message> five = run("p", "peer", 3, 1_000_000);
        for (NativeInbox.Message target : five) {
            try (Chat chat = new Chat(page(null, all(five, BEFORE)))) {
                List<View> parts = chat.parts(target.id);
                check(parts.get(0).performClick(), target.id + " can be tapped");
                check(chat.opened.equals(java.util.Collections.singletonList(target.id)),
                        "a tap opens that picture: " + chat.opened);
                check(chat.parts(target.id).get(0).performLongClick(), target.id + " can be held");
                chat.h.tap("❤️");
                check(chat.session.sent.equals(java.util.Collections.singletonList(
                        THREAD + "|react|" + target.id + "|❤️")), "a reaction goes to it: " + chat.session.sent);
            }
            try (Chat chat = new Chat(page(null, all(five, BEFORE)))) {
                check(chat.parts(target.id).get(0).performLongClick(), target.id + " can be held");
                chat.h.tap("Reply");
                chat.settle();
                ((android.widget.EditText) input(chat.h.rootView)).setText("about that one");
                check(button(chat.h.rootView, "Send").performClick(), "sent");
                chat.settle();
                check(chat.session.sent.size() == 1 && chat.session.sent.get(0).contains("|reply|")
                        && chat.session.sent.get(0).contains("|" + target.id + "|"),
                        "the reply names it: " + chat.session.sent);
            }
        }
    }

    private static View input(View view) {
        if (view instanceof android.widget.EditText && view.getVisibility() == View.VISIBLE
                && ((TextView) view).getText().length() == 0 && inSendBar(view)) return view;
        if (!(view instanceof android.view.ViewGroup)) return null;
        android.view.ViewGroup group = (android.view.ViewGroup) view;
        for (int i = 0; i < group.getChildCount(); i++) {
            View found = input(group.getChildAt(i));
            if (found != null) return found;
        }
        return null;
    }

    /** The search box of the hidden list editor is not the composer's. */
    private static boolean inSendBar(View view) {
        for (Object parent = view.getParent(); parent instanceof View; parent = ((View) parent).getParent()) {
            if (((View) parent).getVisibility() != View.VISIBLE) return false;
        }
        return true;
    }

    private static TextView button(View view, String label) {
        if (view instanceof TextView && label.contentEquals(((TextView) view).getText())) return (TextView) view;
        if (!(view instanceof android.view.ViewGroup)) return null;
        android.view.ViewGroup group = (android.view.ViewGroup) view;
        for (int i = 0; i < group.getChildCount(); i++) {
            TextView found = button(group.getChildAt(i), label);
            if (found != null) return found;
        }
        return null;
    }
}
