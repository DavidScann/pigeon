package org.messengpui.nativeapp;

import android.content.res.Configuration;
import android.graphics.Canvas;
import android.view.View;
import android.view.ViewGroup;
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayDeque;
import org.messengpui.nativeapp.NativeSendFlow.Kind;

import static org.messengpui.nativeapp.NativeInboxViewTest.HISTORY;
import static org.messengpui.nativeapp.NativeInboxViewTest.SECOND;
import static org.messengpui.nativeapp.NativeInboxViewTest.check;
import static org.messengpui.nativeapp.NativeInboxViewTest.find;
import static org.messengpui.nativeapp.NativeInboxViewTest.insert;
import static org.messengpui.nativeapp.NativeInboxViewTest.labels;
import static org.messengpui.nativeapp.NativeInboxViewTest.page;

/** The long-press overlay of a signed-in chat, over the production view, adapter and controller. */
final class MessageOverlayViewTest {
    private static final String CHAT = SECOND.threadId;
    private static final NativeInbox.Message OLD = text("old", "peer", "an old line", 1);
    private static final NativeInbox.Message MIDDLE = text("middle", "peer", "a middle line", 2);
    private static final NativeInbox.Message MINE = text("mine", "local-owner", "my own line", 3);

    private MessageOverlayViewTest() {}

    static void run() {
        placement();
        followsTheRow();
        listMovesUnderIt();
        heldMessageChanges();
        everyKind();
        sendingOff();
        closing();
        accessibility();
        largeText();
        unsendQuestion();
        besideTheCutout();
        rightToLeft();
    }

    private static NativeInbox.Message text(String id, String sender, String body, long at) {
        return new NativeInbox.Message(id, CHAT, sender, body, at);
    }

    private static NativeInbox.Message message(String id, String sender, String body, int kind) {
        return new NativeInbox.Message(id, CHAT, sender, body, 5, null, NativeInbox.Activity.EMPTY, null, false, -1,
                null, false, kind, false, false, null);
    }

    /** A signed-in chat whose route is known, with the phone's tools. */
    private static final class Chat implements AutoCloseable {
        final NativeInboxViewTest.ScriptedSender session = new NativeInboxViewTest.ScriptedSender();
        final ArrayDeque<String> did = new ArrayDeque<>();
        final NativeInboxViewTest.Inbox h;
        final LinearLayout composer;
        /** One while the space around the chat is dark. */
        int dark;

        Chat(Kind route, NativeInbox.Message... newestFirst) { this(route, false, newestFirst); }

        Chat(Kind route, boolean off, NativeInbox.Message... newestFirst) {
            session.off = off;
            NativeInboxViewTest.senderForNext = session;
            NativeInboxViewTest.featuresForNext = new NativeInboxView.Features() {
                public void avatar(TextView view, String thread) {}
                public void openMedia(NativeInbox.Message row) {}
                public void pick(String thread, NativeSendBar bar) {}
                public int accent(String thread) { return Palette.LIGHT.outgoing; }
                public void details(String thread, Runnable refresh, Runnable search) {}
                public void dispose() {}
                public void dim(boolean on) { dark += on ? 1 : -1; }
                public void copy(String text) { did.add("copy " + text); }
                public void shareText(String text) { did.add("share " + text); }
                public boolean canForward(NativeInbox.Message row) { return true; }
                public void forward(NativeInbox.Message row) { did.add("forward " + row.id); }
            };
            try {
                h = new NativeInboxViewTest.Inbox();
                h.complete(null, null, page(null, SECOND));
                h.row(0, null).performClick();
                h.drain();
                h.complete(CHAT, null, page(HISTORY, newestFirst));
            } finally {
                NativeInboxViewTest.senderForNext = null;
                NativeInboxViewTest.featuresForNext = null;
            }
            if (!off) session.checks.remove(0).accept(route);
            composer = (LinearLayout) NativeInboxViewTest.part(h.rootView, 7);
            View.posted.clear();
        }

        /** The row at a position from the top, held as the list's second row so that it counts as on screen. */
        LinearLayout onScreen(int position) {
            h.rows.setSelectionFromTop(0, 0);
            LinearLayout row = h.row(position, null);
            h.rows.showNextRowForTest(row);
            return row;
        }

        static TextView body(LinearLayout row) { return (TextView) row.getChildAt(4); }

        void hold(int position) {
            body(h.row(position, null)).performLongClick();
            check(h.overlay() != null && dark == 1, "overlay open, and dark around the chat");
        }

        /** The store changed: the chat is read again while the overlay is open. */
        void read(NativeInbox.Message... newestFirst) {
            insert();
            h.drain();
            h.complete(CHAT, null, page(HISTORY, newestFirst));
        }

        void lay(int width, int height) {
            MessageOverlay overlay = h.overlay();
            overlay.measure(View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
                    View.MeasureSpec.makeMeasureSpec(height, View.MeasureSpec.EXACTLY));
            overlay.layout(0, 0, width, height);
        }

        View held() { return h.overlay().getChildAt(1); }
        View scrim() { return h.overlay().getChildAt(0); }

        @Override public void close() {
            check(dark == (h.overlay() == null ? 0 : 1), "bright again with the overlay gone");
            h.close();
            check(dark == 0, "and once the screen is left");
        }
    }

    private static void at(View view, int left, int top, String what) {
        check(view.getLeft() == left && view.getTop() == top,
                what + " at " + view.getLeft() + "," + view.getTop() + ", not " + left + "," + top);
    }

    private static void placement() {
        try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE, OLD)) {
            LinearLayout row = chat.onScreen(1);
            row.setTop(300);
            body(chat, row);
            at(chat.held(), 0, 300, "a message with room stays where it is");
            at(chat.h.pill(), 8, 244, "with the pill above it");
            check(chat.held().getBottom() == 390 && chat.held().getRight() == 240, "as large as the bubble");

            row.setTop(20);
            chat.lay(411, 800);
            at(chat.held(), 0, 20, "near the top it stays too");
            check(chat.h.pill().getTop() == 118, "and the pill goes below: " + chat.h.pill().getTop());

            row.setTop(760);
            chat.lay(411, 800);
            at(chat.held(), 0, 654, "under the bar it moves just clear of it");
            check(chat.h.pill().getTop() == 598, "pill above: " + chat.h.pill().getTop());

            TextView body = Chat.body(row);
            body.setMeasuredHeightForTest(1000);
            row.setTop(-400);
            chat.lay(411, 800);
            at(chat.held(), 0, 64, "a very tall message keeps to the space under the pill");
            check(chat.held().getBottom() == 744, "down to the bar: " + chat.held().getBottom());
            Canvas canvas = new Canvas();
            chat.held().draw(canvas);
            check(canvas.drawn.toString().contains("translate 0,-320"), "drawn showing the same part: " + canvas.drawn);

            body.setMeasuredHeightForTest(90);
            body.layout(171, 0, 411, 90);
            row.setTop(300);
            chat.lay(411, 800);
            check(chat.h.pill().getLeft() == 363, "the pill keeps to the message's side: " + chat.h.pill().getLeft());
        }
    }

    private static void body(Chat chat, LinearLayout row) {
        chat.hold(1);
        chat.lay(411, 800);
    }

    private static void followsTheRow() {
        try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE, OLD)) {
            LinearLayout row = chat.onScreen(1);
            row.setTop(300);
            chat.hold(1);
            chat.lay(411, 800);
            MessageOverlay overlay = chat.h.overlay();
            int asked = overlay.layoutRequestsForTest();
            overlay.getViewTreeObserver().dispatchForTest();
            check(overlay.layoutRequestsForTest() == asked, "a layout that moved nothing asks for none");
            row.setTop(340);
            overlay.getViewTreeObserver().dispatchForTest();
            check(overlay.layoutRequestsForTest() > asked, "a row that moved is followed");
            chat.h.rows.showNextRowForTest(null);
            overlay.getViewTreeObserver().dispatchForTest();
            check(chat.h.overlay() == null, "a message that left the screen closes it");
            check(overlay.getViewTreeObserver().listenersForTest() == 0, "and nothing keeps watching");
        }
        try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE, OLD)) {
            LinearLayout row = chat.onScreen(1);
            chat.hold(1);
            chat.lay(411, 800);
            View held = chat.held();
            MessageOverlay overlay = chat.h.overlay();
            Canvas before = new Canvas();
            held.draw(before);
            check(before.drawn.length() > 0, "the held message is drawn");
            // The list hands the row to another message.
            chat.h.row(0, row);
            Canvas after = new Canvas();
            held.draw(after);
            check(after.drawn.length() == 0, "a row rebound to another message is not drawn: " + after.drawn);
            overlay.getViewTreeObserver().dispatchForTest();
            check(chat.h.overlay() == null, "and the overlay closes");
        }
    }

    private static void listMovesUnderIt() {
        // A newer message: the overlay closes, and the buttons it had do nothing.
        try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE, OLD)) {
            chat.hold(1);
            TextView reply = chat.h.button("Reply"), copy = chat.h.button("Copy");
            TextView like = (TextView) chat.h.pill().getChildAt(0);
            chat.read(text("newer", "peer", "news", 4), MINE, MIDDLE, OLD);
            check(chat.h.overlay() == null, "a new message closes it");
            reply.performClick();
            copy.performClick();
            like.performClick();
            check(chat.did.isEmpty() && chat.session.sent.isEmpty()
                    && chat.composer.getVisibility() == View.VISIBLE, "nothing acts after the list moved");
        }
        // Older rows arrive: every position shifts, the held message and the newest do not.
        for (String action : new String[] {"react", "Edit", "Unsend", "Copy"}) {
            try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE)) {
                chat.hold(1);
                chat.read(MINE, MIDDLE, OLD, text("older", "peer", "older still", 0));
                check(chat.h.overlay() != null, "a read that leaves the message alone keeps it open");
                if (action.equals("react")) {
                    ((TextView) chat.h.pill().getChildAt(0)).performClick();
                    check(chat.session.sent.size() == 1 && chat.session.sent.get(0).contains("|react|")
                            && chat.session.sent.get(0).contains("|mine|"), "the held message: " + chat.session.sent);
                } else if (action.equals("Edit")) {
                    chat.h.tap("Edit");
                    EditText input = input(chat.composer);
                    check("my own line".contentEquals(input.getText().toString()), "edits the held message");
                } else if (action.equals("Unsend")) {
                    chat.h.tap("Unsend");
                    chat.h.tap("Unsend for everyone");
                    check(chat.session.sent.size() == 1 && chat.session.sent.get(0).endsWith("|unsend|mine"),
                            "unsends the held message: " + chat.session.sent);
                } else {
                    chat.h.tap("Copy");
                    check("copy my own line".equals(chat.did.poll()), "copies the held message");
                }
            }
        }
        // A message between disappears: the held one now stands where another did.
        for (String action : new String[] {"Copy", "react"}) {
            try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE, OLD)) {
                chat.hold(0);
                chat.read(MINE, OLD, text("older", "peer", "older still", 0));
                check(chat.h.overlay() != null, "another message going leaves it open");
                if (action.equals("Copy")) {
                    chat.h.tap("Copy");
                    check("copy an old line".equals(chat.did.poll()), "copies the held message, not its neighbour");
                } else {
                    ((TextView) chat.h.pill().getChildAt(0)).performClick();
                    check(chat.session.sent.size() == 1 && chat.session.sent.get(0).contains("|old|"),
                            "reacts to the held message: " + chat.session.sent);
                }
            }
        }
    }

    private static EditText input(LinearLayout composer) {
        ViewGroup entry = (ViewGroup) composer.getChildAt(1);
        for (int i = 0; i < entry.getChildCount(); i++)
            if (entry.getChildAt(i) instanceof EditText) return (EditText) entry.getChildAt(i);
        throw new AssertionError("no input");
    }

    private static void heldMessageChanges() {
        NativeInbox.Message unsent = new NativeInbox.Message("middle", CHAT, "peer", "", 2, null,
                NativeInbox.Activity.EMPTY, null, false, -1, null, false, NativeInbox.KIND_TEXT, false, true, null);
        NativeInbox.Message edited = new NativeInbox.Message("middle", CHAT, "peer", "a middle line, edited", 2, null,
                NativeInbox.Activity.EMPTY, null, false, -1, null, false, NativeInbox.KIND_TEXT, true, false, null);
        NativeInbox.Message reacted = new NativeInbox.Message("middle", CHAT, "peer", "a middle line", 2, null,
                NativeInbox.Activity.EMPTY, null, false, -1, null, false, NativeInbox.KIND_TEXT, false, false, "x 1",
                null, false, "x");
        NativeInbox.Message others = new NativeInbox.Message("middle", CHAT, "peer", "a middle line", 2, null,
                NativeInbox.Activity.EMPTY, null, false, -1, null, false, NativeInbox.KIND_TEXT, false, false, "x 1");
        String[] what = {"unsent", "expired", "edited", "my reaction changed"};
        NativeInbox.Message[][] next = {{MINE, unsent, OLD}, {MINE, OLD}, {MINE, edited, OLD}, {MINE, reacted, OLD}};
        for (int i = 0; i < what.length; i++) {
            try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE, OLD)) {
                chat.hold(1);
                TextView copy = chat.h.button("Copy");
                chat.read(next[i]);
                check(chat.h.overlay() == null, what[i] + " closes it");
                copy.performClick();
                check(chat.did.isEmpty(), what[i] + " leaves nothing to press");
            }
        }
        try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE, OLD)) {
            chat.hold(1);
            chat.read(MINE, others, OLD);
            check(chat.h.overlay() != null, "someone else's reaction leaves it open");
        }
    }

    private static void everyKind() {
        LinkCard link = new LinkCard("Story", "", "https://example.org/s", "example.org", false, 1, false);
        NativeInbox.Message card = message("card", "local-owner", "look", NativeInbox.KIND_TEXT);
        card.card = link;
        NativeInbox.Message theirs = message("their-card", "peer", "", NativeInbox.KIND_TEXT);
        theirs.card = link;
        Object[][] cases = {
                {message("t", "peer", "words", NativeInbox.KIND_TEXT), "Reply,Copy,Forward,More", "Share"},
                {message("t", "local-owner", "words", NativeInbox.KIND_TEXT), "Reply,Copy,Forward,Edit,Unsend,More", "Share"},
                {message("p", "peer", "", NativeInbox.KIND_IMAGE), "Reply,Forward", ""},
                {message("p", "local-owner", "", NativeInbox.KIND_IMAGE), "Reply,Forward,Unsend", ""},
                {message("p", "local-owner", "caption", NativeInbox.KIND_IMAGE), "Reply,Copy,Forward,Unsend,More", "Share"},
                {message("v", "local-owner", "", NativeInbox.KIND_VIDEO), "Reply,Forward,Unsend", ""},
                {message("s", "peer", "", NativeInbox.KIND_STICKER), "Reply,Forward", ""},
                {message("s", "local-owner", "", NativeInbox.KIND_STICKER), "Reply,Forward,Unsend", ""},
                {message("a", "peer", "", NativeInbox.KIND_VOICE), "Reply,Forward", ""},
                {message("a", "local-owner", "", NativeInbox.KIND_VOICE), "Reply,Forward,Unsend", ""},
                {message("d", "peer", "", NativeInbox.KIND_DOCUMENT), "Reply,Forward", ""},
                {card, "Reply,Copy,Forward,Edit,Unsend,More", "Share,Copy link"},
                {theirs, "Reply,Forward,More", "Share,Copy link"}};
        for (Kind route : new Kind[] {Kind.PLAIN, Kind.ENCRYPTED}) {
            for (Object[] one : cases) {
                NativeInbox.Message held = (NativeInbox.Message) one[0];
                try (Chat chat = new Chat(route, held)) {
                    LinearLayout row = chat.h.row(0, null);
                    // A picture or a card is held where it is shown.
                    View pressed = held.card != null && held.body.isEmpty() ? row.getChildAt(5) : Chat.body(row);
                    pressed.performLongClick();
                    String name = route + " " + held.senderId + " kind " + held.kind + " " + held.id;
                    check(chat.h.overlay() != null, name + " opens");
                    // Only an encrypted chat takes a bump, which is always under More.
                    boolean bumps = route == Kind.ENCRYPTED;
                    String bar = (String) one[1], more = (String) one[2];
                    if (bumps) {
                        if (more.isEmpty()) bar += ",More";
                        more = more.isEmpty() ? "Bump" : more + ",Bump";
                    }
                    check(bar.equals(labels(chat.h.bar())), name + " bar: " + labels(chat.h.bar()));
                    if (!more.isEmpty()) {
                        chat.h.tap("More");
                        check(more.equals(labels(chat.h.sheet())), name + " More: " + labels(chat.h.sheet()));
                    }
                    check(chat.h.pill().getChildCount() == 7, name + " reactions");
                }
            }
        }
    }

    private static void sendingOff() {
        for (Kind route : new Kind[] {Kind.REQUEST, Kind.SPAM, Kind.BLOCKED, Kind.HIDDEN, Kind.READ_ONLY}) {
            try (Chat chat = new Chat(route, MINE, MIDDLE)) {
                chat.hold(1);
                check("Copy,Forward,More".equals(labels(chat.h.bar())), route + ": " + labels(chat.h.bar()));
                check(chat.h.pill().getVisibility() == View.GONE, route + " offers no reaction");
                check(chat.composer.getVisibility() != View.INVISIBLE, route + " has no composer to hold in place");
            }
        }
        try (Chat chat = new Chat(Kind.PLAIN, true, MINE, MIDDLE)) {
            chat.hold(1);
            check("Copy,Forward,More".equals(labels(chat.h.bar())), "sending off: " + labels(chat.h.bar()));
            check(chat.h.pill().getVisibility() == View.GONE && chat.session.sent.isEmpty(), "sending off: no reaction");
        }
    }

    private static void closing() {
        try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE)) {
            chat.hold(1);
            check("Close".contentEquals(chat.scrim().getContentDescription()) && chat.scrim().performClick(),
                    "a tap outside");
            check(chat.h.overlay() == null && chat.composer.getVisibility() == View.VISIBLE, "closes it");

            chat.hold(1);
            chat.h.view.back();
            check(chat.h.overlay() == null && chat.h.controller.state().screen == NativeInboxController.Screen.HISTORY,
                    "Back closes it and keeps the chat");

            chat.hold(1);
            chat.lay(411, 800);
            chat.lay(411, 500);
            View.runPostedForTest();
            check(chat.h.overlay() != null, "a shorter window, as with the keyboard, keeps it");
            chat.lay(800, 411);
            View.runPostedForTest();
            check(chat.h.overlay() == null, "a turned window closes it");

            chat.hold(1);
            TextView copy = chat.h.button("Copy");
            chat.h.controller.openThread("elsewhere");
            chat.h.drain();
            check(chat.h.overlay() == null, "leaving the chat closes it");
            copy.performClick();
            check(chat.did.isEmpty(), "with nothing left to press");
        }
        try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE)) {
            chat.hold(1);
            TextView copy = chat.h.button("Copy");
            MessageOverlay overlay = chat.h.overlay();
            chat.h.view.dispose();
            check(chat.h.window.getChildCount() == 1 && overlay.getViewTreeObserver().listenersForTest() == 0,
                    "signing out or turning the screen takes it down");
            copy.performClick();
            check(chat.did.isEmpty(), "a disposed screen does nothing");
        }
        try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE)) {
            chat.hold(1);
            chat.session.revision++;
            chat.h.view.refreshSend();
            check(chat.h.overlay() == null, "a changed route closes it");
        }
    }

    private static void accessibility() {
        try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE)) {
            LinearLayout row = chat.onScreen(0);
            View.posted.clear();
            chat.hold(0);
            check(chat.h.rootView.getImportantForAccessibility()
                    == View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS, "only the overlay is read");
            View held = chat.held();
            check("peer. a middle line".contentEquals(held.getContentDescription()),
                    "the held message is read: " + held.getContentDescription());
            View.runPostedForTest();
            check(held.performedForTest().contains(AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS),
                    "focus moves to the held message");
            for (int i = 0; i < chat.h.bar().getChildCount(); i++)
                check(chat.h.bar().getChildAt(i).getContentDescription() != null
                        || ((TextView) chat.h.bar().getChildAt(i)).length() > 0, "every action has a label");
            for (int i = 0; i < chat.h.pill().getChildCount(); i++)
                check(chat.h.pill().getChildAt(i).getContentDescription() != null, "every reaction has a label");
            chat.h.view.back();
            check(chat.h.rootView.getImportantForAccessibility() == 0, "the chat is read again");
            View.runPostedForTest();
            check(Chat.body(row).performedForTest().contains(AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS),
                    "and focus goes back to the message");
        }
        try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE)) {
            LinearLayout row = chat.onScreen(0);
            chat.hold(0);
            View.posted.clear();
            chat.h.tap("Reply");
            View.runPostedForTest();
            check(Chat.body(row).performedForTest().isEmpty(), "Reply leaves focus with the composer");
        }
    }

    private static void largeText() {
        Configuration screen = Configuration.current;
        float scale = screen.fontScale;
        int width = screen.screenWidthDp;
        screen.fontScale = 2;
        screen.screenWidthDp = 360;
        try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE)) {
            chat.hold(1);
            check("Reply,Copy,More".equals(labels(chat.h.bar())), "fewer places with large text: " + labels(chat.h.bar()));
            chat.h.tap("More");
            check("Forward,Edit,Unsend,Share".equals(labels(chat.h.sheet())), "the rest under More: " + labels(chat.h.sheet()));
            chat.h.tap("Unsend");
            check(chat.session.sent.isEmpty() && chat.h.button("Unsend for everyone") != null, "Unsend under More asks too");
        } finally {
            screen.fontScale = scale;
            screen.screenWidthDp = width;
        }
    }

    private static void besideTheCutout() {
        Configuration screen = Configuration.current;
        int width = screen.screenWidthDp;
        screen.screenWidthDp = 800;
        try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE)) {
            chat.h.rootView.setPadding(80, 24, 30, 40);
            LinearLayout row = chat.onScreen(1);
            TextView body = Chat.body(row);
            body.layout(0, 0, 240, 90);
            chat.hold(1);
            chat.lay(800, 360);
            ViewGroup bar = chat.h.bar();
            View panel = chat.h.overlay().getChildAt(3);
            check(panel.getPaddingLeft() == 80 && panel.getPaddingRight() == 30 && panel.getPaddingBottom() == 40,
                    "the bar's buttons keep clear of the cutout and system bars");
            check(panel.getRight() == 800 && panel.getBottom() == 360, "its colour still reaches the edges");
            check(bar.getChildCount() > 0, "with its buttons");
            View pill = chat.h.pill();
            check(pill.getLeft() >= 88 && pill.getRight() <= 762 && pill.getTop() >= 32,
                    "the pill too: " + pill.getLeft() + "," + pill.getTop() + " to " + pill.getRight());
        } finally {
            screen.screenWidthDp = width;
        }
    }

    private static void rightToLeft() {
        Configuration screen = Configuration.current;
        int direction = screen.layoutDirection;
        for (int way : new int[] {0, View.LAYOUT_DIRECTION_RTL}) {
            screen.layoutDirection = way;
            try (Chat chat = new Chat(Kind.PLAIN, MINE, MIDDLE)) {
                chat.hold(1);
                for (String label : new String[] {"Reply", "Forward", "Copy"}) {
                    Canvas canvas = new Canvas();
                    chat.h.button(label).getCompoundDrawablesRelative()[1].draw(canvas);
                    // Forward is Reply's arrow mirrored, and right-to-left mirrors both once more.
                    int turns = label.equals("Copy") ? 0 : (way == View.LAYOUT_DIRECTION_RTL ? 1 : 0)
                            + (label.equals("Forward") ? 1 : 0);
                    check(canvas.drawn.toString().split("mirror;", -1).length - 1 == turns,
                            "arrows turn with the layout: " + label);
                }
            } finally {
                screen.layoutDirection = direction;
            }
        }
    }

    private static void unsendQuestion() {
        try (Chat chat = new Chat(Kind.ENCRYPTED, MINE, MIDDLE)) {
            chat.hold(1);
            chat.lay(411, 800);
            chat.h.tap("Unsend");
            TextView unsend = chat.h.button("Unsend for everyone"), cancel = chat.h.button("Cancel");
            ViewGroup question = (ViewGroup) cancel.getParent();
            check(question.getChildAt(question.getChildCount() - 1) == cancel && cancel.getMinHeight() >= 72,
                    "Cancel is where the bar was, so a double press does not unsend");
            check(find(chat.h.overlay(), "Unsend for everyone?") != null, "it says what it asks");
            chat.read(MINE, MIDDLE, OLD);
            check(chat.h.button("Unsend for everyone") == unsend && chat.session.sent.isEmpty(),
                    "a read leaves the question where it is");
            unsend.performClick();
            unsend.performClick();
            check(chat.session.sent.size() == 1 && chat.session.sent.get(0).endsWith("|unsend|mine"), "once");
        }
        try (Chat chat = new Chat(Kind.ENCRYPTED, MINE, MIDDLE)) {
            chat.hold(1);
            chat.h.tap("Unsend");
            TextView unsend = chat.h.button("Unsend for everyone");
            chat.read(text("newer", "peer", "news", 4), MINE, MIDDLE);
            unsend.performClick();
            check(chat.h.overlay() == null && chat.session.sent.isEmpty(), "a new message withdraws the question");
        }
    }
}
