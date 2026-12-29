package org.messengpui.nativeapp;

import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** Double tap to react, swiping a chat row, pulling the list down and the recent searches. */
public final class GesturesTest {
    private static final NativeInbox.Message CHAT = NativeInboxViewTest.SECOND;
    private static final String THREAD = CHAT.threadId;
    private static final String HEART = MessageActions.QUICK.get(0);
    private static final int BODY = 4;
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    public static void main(String[] args) {
        oneTapWaitsOnlyForTheTime();
        aSecondTapSendsOneHeart();
        aSecondTapTakesTheHeartBack();
        nothingToReactToDoesNotWait();
        aFlickIsNeverATap();
        aLinkAndAFileOpenAtOnce();
        holdingTheGroundOpensTheThemes();
        rowsThatStillMoveAreOnlyStopped();
        aSwipeOnlyOpensTheActions();
        aSwipeLeavesScrollingAndTheEdges();
        aRightToLeftSwipeGoesTheOtherWay();
        talkBackHasTheActions();
        theRowsWaitForAFingerAtRest();
        aPullReadsTheListAgain();
        aPullWithoutAConnectionTriesItAgain();
        savedChatsStayOnScreenAsTheConnectionChanges();
        unreadChatsOpenAtTheirFirstUnreadMessage();
        aPullNeedsTheTopOfTheChatList();
        aChatOpenedFromASearchIsKept();
        theRecentSearchesStandWhereTheListIs();
        aNewGroupOpensUnderTheDetails();
        aStatusPollReachesTheFeatures();
        aHeldChatIsLookedAtAndNotOpened();
        thePreviewClosesWithWhatItShows();
        whereThePreviewGoes();
        System.out.println("PASS " + assertions + " gesture assertions.");
    }

    /** A refused pin is said from here, on the chat list as anywhere. */
    private static void aStatusPollReachesTheFeatures() {
        NativeInbox.Message chat = new NativeInbox.Message("m", THREAD, "8", "Hello", 1000);
        try (Screen screen = new Screen(chat)) {
            screen.h.view.refreshSend();
            check(screen.phone.count("status") == 1, "a status poll is told to the features");
        }
    }

    private static ChatPreview preview(Screen s) {
        return s.h.window.getChildCount() > 1 ? (ChatPreview) s.h.window.getChildAt(1) : null;
    }

    private static ChatPreview hold(Screen s, NativeInbox.Message... found) {
        s.phone.previews = true;
        s.h.row(0, null).performLongClick();
        s.h.complete(THREAD, null, NativeInboxViewTest.page(null, found));
        return preview(s);
    }

    private static void aHeldChatIsLookedAtAndNotOpened() {
        NativeInbox.Message chat = new NativeInbox.Message("m", THREAD, "8", "Hello", 1000);
        NativeInbox.Message older = new NativeInbox.Message("l", THREAD, "8", "Before", 900);
        try (Screen s = new Screen(chat)) {
            ChatPreview open = hold(s, chat, older);
            check(open != null, "a preview");
            ListView shown = (ListView) ((ViewGroup) open.getChildAt(1)).getChildAt(0);
            check(shown.getAdapter().getCount() == 2, "its messages");
            check(s.h.controller.state().screen == NativeInboxController.Screen.THREADS
                    && s.phone.count("opened " + THREAD) == 0, "nothing is opened, so nothing is read: " + s.phone.did);
            s.h.view.back();
            check(preview(s) == null && s.phone.did.equals(Arrays.asList("previewed")) && s.h.exits == 0,
                    "back closes it alone: " + s.phone.did);
            open = hold(s, chat, older);
            open.getChildAt(0).performClick();
            check(preview(s) == null, "so does a tap beside it");
            open = hold(s, chat, older);
            LinearLayout menu = (LinearLayout) open.getChildAt(2);
            ViewGroup rows = (ViewGroup) ((ViewGroup) menu.getChildAt(2)).getChildAt(0);
            check(rows.getChildCount() == s.phone.offered.size(), "every choice");
            rows.getChildAt(0).performClick();
            check(preview(s) == null && s.phone.count("chose " + s.phone.offered.get(0).label) == 1, "a choice");
            s.phone.did.clear();
            open = hold(s, chat, older);
            View card = open.getChildAt(1);
            touch(card, MotionEvent.ACTION_DOWN, 20, 20, 0);
            touch(card, MotionEvent.ACTION_MOVE, 20, 90, 20);
            touch(card, MotionEvent.ACTION_UP, 20, 90, 40);
            check(preview(s) != null, "a drag only scrolls");
            card.performClick();
            check(preview(s) == null && s.phone.count("previewed") == 0
                    && THREAD.equals(s.h.controller.state().selectedThreadId), "a tap opens the chat");
        }
    }

    private static void thePreviewClosesWithWhatItShows() {
        NativeInbox.Message chat = new NativeInbox.Message("m", THREAD, "8", "Hello", 1000);
        try (Screen s = new Screen(chat)) {
            check(((ViewGroup) hold(s).getChildAt(1)).getChildAt(0) instanceof TextView, "a chat with nothing saved");
            s.h.view.back();
            s.phone.previews = true;
            s.h.row(0, null).performLongClick();
            s.phone.opens.accept(THREAD);
            while (!s.h.worker.isEmpty()) s.h.worker.remove().run();
            s.h.drain();
            check(preview(s) == null, "an answer that comes after the chat was opened shows nothing");
        }
        try (Screen s = new Screen(chat)) {
            hold(s, chat);
            s.h.view.dispose();
            check(preview(s) == null && s.phone.count("previewed") == 1, "gone with its screen");
        }
    }

    private static void whereThePreviewGoes() {
        int[] at = new int[8];
        ChatPreview.place(at, 0, 24, 400, 800, 1, 600, false);
        check(at[0] == 16 && at[1] == 40 && at[2] == 368 && at[4] == 16 && at[5] == at[1] + at[3] + 12
                && at[5] + at[7] == 784 && at[3] > at[7], "the card over the menu " + Arrays.toString(at));
        ChatPreview.place(at, 0, 24, 400, 800, 1, 100, false);
        check(at[7] == 100 && at[5] + at[7] == 784, "a short menu leaves the card more " + Arrays.toString(at));
        ChatPreview.place(at, 0, 24, 400, 800, 1, 600, true);
        check(at[0] + at[2] == 384 && at[4] + at[6] == 384, "from the right " + Arrays.toString(at));
        ChatPreview.place(at, 0, 24, 800, 400, 1, 600, false);
        check(at[4] == at[0] + at[2] + 12 && at[4] + at[6] <= 784 && at[5] + at[7] == 384 && at[1] + at[3] == 384,
                "side by side " + Arrays.toString(at));
        ChatPreview.place(at, 0, 24, 220, 160, 1, 600, false);
        for (int one : at) check(one >= 0, "a tiny window " + Arrays.toString(at));
    }

    /** What the screen asked of the features, and what they answer. */
    private static final class Phone implements NativeInboxView.Features {
        final List<String> did = new ArrayList<>(), recent = new ArrayList<>();
        boolean online = true, lost, link;
        long answer = NativeHistory.LOADING;
        int parts;
        java.util.function.Consumer<String> opens;
        /** Whether a held chat has a preview, or only its menu. */
        boolean previews;
        List<ChatDetails.Item> offered = ChatDetails.menu(null, false, true, 0);
        @Override public void heldMenu(String thread, boolean unread, Runnable refresh, Runnable search,
                java.util.function.Consumer<ChatPreview.Menu> ready) {
            ready.accept(!previews ? null : new ChatPreview.Menu("Name", offered, item -> null,
                    item -> did.add("chose " + item.label)));
        }
        @Override public void previewed() { did.add("previewed"); }
        @Override public void opened(String thread) { did.add("opened " + thread); }
        @Override public void avatar(TextView view, String thread) {}
        @Override public void openMedia(NativeInbox.Message row) { did.add("media " + row.id); }
        @Override public void pick(String thread, NativeSendBar bar) {}
        @Override public int accent(String thread) { return Palette.LIGHT.outgoing; }
        @Override public void details(String thread, Runnable refresh, Runnable search) {}
        @Override public void customize(String thread, Runnable refresh) { did.add("theme " + thread); }
        @Override public void dispose() {}
        @Override public long mediaStamp(NativeInbox.Message row) { return parts; }
        @Override public boolean openLink(TextView message, float x, float y) {
            if (link) did.add("link");
            return link;
        }
        @Override public void listMenu(String thread, boolean unread, Runnable refresh, Runnable search) {
            did.add("menu " + thread);
        }
        @Override public void listAction(String thread, SwipeRow.Act act, boolean unread, Runnable refresh,
                Runnable search) {
            did.add(act + " " + thread);
        }
        @Override public boolean connected() { return online; }
        @Override public String connectionLine() { return online ? "" : "Offline"; }
        @Override public boolean reconnect() {
            did.add("reconnect");
            return lost;
        }
        @Override public long askOlder(String thread, long shownMs) {
            did.add("ask " + thread + " " + shownMs);
            return answer;
        }
        @Override public long olderState(String thread) { return answer; }
        @Override public List<String> recentSearches() { return new ArrayList<>(recent); }
        @Override public void rememberSearch(String thread) {
            did.add("remember " + thread);
            recent.remove(thread);
            recent.add(0, thread);
        }
        @Override public void forgetSearch(String thread) {
            if (thread == null) recent.clear();
            else recent.remove(thread);
        }
        @Override public void chatHeading(String thread, java.util.function.Consumer<String> ready) {
            ready.accept("Name of " + thread);
        }
        @Override public void opens(java.util.function.Consumer<String> open) { opens = open; }
        @Override public void statusMoved(java.util.function.Supplier<List<String>> shown) {
            did.add("status " + shown.get());
        }

        int count(String start) {
            int count = 0;
            for (String one : did) if (one.startsWith(start)) count++;
            return count;
        }
    }

    private static final class Screen implements AutoCloseable {
        final Phone phone = new Phone();
        final NativeInboxViewTest.ScriptedSender session = new NativeInboxViewTest.ScriptedSender();
        final NativeInboxViewTest.Inbox h;

        Screen(NativeInbox.Message... chats) {
            NativeInboxViewTest.senderForNext = session;
            NativeInboxViewTest.featuresForNext = phone;
            try {
                h = new NativeInboxViewTest.Inbox();
                h.complete(null, null, NativeInboxViewTest.page(null, chats));
            } finally {
                NativeInboxViewTest.senderForNext = null;
                NativeInboxViewTest.featuresForNext = null;
            }
            phone.did.clear();
        }

        /** Opens the first chat with these messages, newest first, and lets it send. */
        Screen open(NativeInbox.Message... newestFirst) {
            h.row(0, null).performClick();
            h.drain();
            h.complete(THREAD, null, new NativeInbox.Page(newestFirst, null, null, 0));
            if (!session.checks.isEmpty()) session.checks.remove(0).accept(NativeSendFlow.Kind.PLAIN);
            settle();
            phone.did.clear();
            return this;
        }

        void settle() {
            h.drain();
            h.rows.runPosted();
            h.drain();
        }

        LinearLayout row(String id, LinearLayout recycled) {
            return (LinearLayout) h.adapter.getView(h.adapter.find(id), recycled, h.rows);
        }

        /** The recent searches, over the list. */
        RecentPanel panel() {
            FrameLayout area = (FrameLayout) NativeInboxViewTest.part(h.rootView, 4);
            return (RecentPanel) area.getChildAt(3);
        }

        PullRefresh sign() {
            return (PullRefresh) ((FrameLayout) NativeInboxViewTest.part(h.rootView, 4)).getChildAt(2);
        }

        @Override public void close() { h.close(); }
    }

    private static NativeInbox.Message text(String id, boolean unsent, String mine) {
        return new NativeInbox.Message(id, THREAD, "peer", "words " + id, 1000, null, null, null, false, -1, "Robin",
                false, NativeInbox.KIND_TEXT, false, unsent, mine == null ? null : mine + " 1", null, false, mine);
    }

    private static boolean timed(Screen screen, String id, LinearLayout row) {
        screen.row(id, row);
        return row.getChildAt(0).getVisibility() == View.VISIBLE;
    }

    private static void tap(LinearLayout row) { row.getChildAt(BODY).performClick(); }

    private static void oneTapWaitsOnlyForTheTime() {
        // Two messages, so that the older one's time is not already shown by a tap.
        try (Screen s = new Screen(CHAT).open(text("m2", false, null), text("m1", false, null))) {
            LinearLayout row = s.row("m2", null);
            tap(row);
            check(!timed(s, "m2", row), "the time waits for a second tap");
            check(row.getChildAt(BODY).runDelayed(), "a wait is running");
            check(timed(s, "m2", row) && s.session.sent.isEmpty(), "then the time shows and nothing is sent");
        }
    }

    private static void aSecondTapSendsOneHeart() {
        try (Screen s = new Screen(CHAT).open(text("m2", false, null), text("m1", false, null))) {
            LinearLayout row = s.row("m2", null);
            tap(row);
            tap(row);
            check(s.session.sent.equals(Arrays.asList(THREAD + "|react|m2|" + HEART)), "sent " + s.session.sent);
            tap(row);
            check(!timed(s, "m2", row), "a third tap does not even show the time");
            tap(row);
            check(s.session.sent.size() == 1, "a third and fourth tap add nothing: " + s.session.sent);
            row.getChildAt(BODY).runDelayed();
            check(!timed(s, "m2", row), "and no time shows");
        }
    }

    private static void aSecondTapTakesTheHeartBack() {
        try (Screen s = new Screen(CHAT).open(text("m2", false, HEART), text("m1", false, null))) {
            LinearLayout row = s.row("m2", null);
            tap(row);
            tap(row);
            check(s.session.sent.equals(Arrays.asList(THREAD + "|react|m2|")), "removed " + s.session.sent);
        }
    }

    private static void nothingToReactToDoesNotWait() {
        try (Screen s = new Screen(CHAT)) {
            s.session.off = true;
            s.open(text("m2", false, null), text("m1", false, null));
            LinearLayout row = s.row("m2", null);
            tap(row);
            check(timed(s, "m2", row), "sending off: the time shows at once");
            tap(row);
            check(!timed(s, "m2", row) && s.session.sent.isEmpty(), "and a second tap is just a tap");
        }
        try (Screen s = new Screen(CHAT).open(text("m2", true, null), text("m1", false, null))) {
            LinearLayout row = s.row("m2", null);
            tap(row);
            tap(row);
            check(s.session.sent.isEmpty(), "an unsent message cannot be reacted to");
        }
    }

    private static void aFlickIsNeverATap() {
        try (Screen s = new Screen(CHAT).open(text("m1", false, null))) {
            LinearLayout row = s.row("m1", null);
            int[] last = {-1};
            row.setOnTouchListener((view, event) -> { last[0] = event.getActionMasked(); return true; });
            touch(row, MotionEvent.ACTION_DOWN, 100, 40, 0);
            touch(row, MotionEvent.ACTION_UP, 104, 45, 50);
            check(last[0] == MotionEvent.ACTION_UP, "a finger that hardly moved taps");
            touch(row, MotionEvent.ACTION_DOWN, 100, 40, 100);
            touch(row, MotionEvent.ACTION_UP, 100, 400, 150);
            check(last[0] == MotionEvent.ACTION_CANCEL, "one that left before any movement was told does not");
        }
    }

    private static void holdingTheGroundOpensTheThemes() {
        try (Screen s = new Screen(CHAT)) {
            touch(s.h.rows, MotionEvent.ACTION_DOWN, 100, 900, 1000);
            s.h.rows.runDelayed();
            check(s.phone.did.isEmpty(), "the list of chats has no ground to hold");
            touch(s.h.rows, MotionEvent.ACTION_UP, 100, 900, 1500);
            android.graphics.drawable.Drawable lit = s.h.rows.getSelector();
            s.open(text("m1", false, null));
            check(s.h.rows.getSelector() != lit, "no row of a chat lights up under a finger");
            touch(s.h.rows, MotionEvent.ACTION_DOWN, 100, 900, 2000);
            check(s.h.rows.runDelayed() && s.phone.did.equals(Arrays.asList("theme " + THREAD)), "a long press: " + s.phone.did);
            touch(s.h.rows, MotionEvent.ACTION_UP, 100, 900, 2600);
            s.h.rows.runDelayed();
            check(s.phone.did.size() == 1, "once");
            s.phone.did.clear();
            touch(s.h.rows, MotionEvent.ACTION_DOWN, 100, 900, 3000);
            touch(s.h.rows, MotionEvent.ACTION_MOVE, 104, 903, 3100);
            touch(s.h.rows, MotionEvent.ACTION_MOVE, 104, 930, 3200);
            s.h.rows.runDelayed();
            touch(s.h.rows, MotionEvent.ACTION_UP, 104, 930, 3600);
            touch(s.h.rows, MotionEvent.ACTION_DOWN, 100, 900, 4000);
            touch(s.h.rows, MotionEvent.ACTION_UP, 100, 900, 4100);
            s.h.rows.runDelayed();
            check(s.phone.did.isEmpty(), "scrolling and tapping are not: " + s.phone.did);

            LinearLayout row = s.row("m1", null);
            for (int i = 0; i < row.getChildCount(); i++) row.getChildAt(i).layout(0, 0, 0, 0);
            row.getChildAt(BODY).layout(52, 20, 112, 60);
            check(!GroundHold.ground(row, 60, 30), "the message is not ground");
            check(GroundHold.ground(row, 160, 30) && GroundHold.ground(row, 60, 70), "beside and under it is");
            row.getChildAt(0).layout(0, 0, 360, 20);
            check(GroundHold.ground(row, 100, 10), "and so is the time over it");
        }
    }

    private static void rowsThatStillMoveAreOnlyStopped() {
        android.widget.ListView rows = new android.widget.ListView(new android.content.Context());
        int[] held = {0};
        GroundHold hold = new GroundHold(rows, () -> held[0]++);
        hold.moved(5000);
        hold.touch(new MotionEvent(MotionEvent.ACTION_DOWN, 10, 10, 5050, 1));
        rows.runDelayed();
        check(held[0] == 0, "a finger that stops the rows holds nothing");
        hold.touch(new MotionEvent(MotionEvent.ACTION_DOWN, 10, 10, 5200, 1));
        check(!hold.touch(new MotionEvent(MotionEvent.ACTION_MOVE, 11, 10, 5300, 1)), "the rows still hear of it");
        rows.runDelayed();
        check(held[0] == 1 && hold.touch(new MotionEvent(MotionEvent.ACTION_UP, 11, 10, 5700, 1)), "once it is long they do not");
    }

    private static void aLinkAndAFileOpenAtOnce() {
        try (Screen s = new Screen(CHAT).open(text("m1", false, null))) {
            s.phone.link = true;
            tap(s.row("m1", null));
            check(s.phone.did.equals(Arrays.asList("link")) && s.session.sent.isEmpty(), "link " + s.phone.did);
        }
        NativeInbox.Message file = new NativeInbox.Message("f1", THREAD, "peer", "a file", 1000, null, null, null,
                false, -1, "Robin", false, NativeInbox.KIND_DOCUMENT, false, false, null);
        try (Screen s = new Screen(CHAT)) {
            s.phone.parts = 1;
            s.open(file);
            LinearLayout row = s.row("f1", null);
            tap(row);
            tap(row);
            check(s.phone.count("media f1") == 2 && s.session.sent.isEmpty(), "files open at once: " + s.phone.did);
        }
    }

    private static void touch(View view, int action, float x, float y, long at) {
        view.dispatchTouchEvent(new MotionEvent(action, x, y, at, 1));
    }

    private static void swipe(View row, float from, float to, float rise) {
        touch(row, MotionEvent.ACTION_DOWN, from, 40, 0);
        touch(row, MotionEvent.ACTION_MOVE, (from + to) / 2, 40 + rise / 2, 50);
        touch(row, MotionEvent.ACTION_MOVE, to, 40 + rise, 100);
        touch(row, MotionEvent.ACTION_UP, to, 40 + rise, 150);
    }

    private static void aSwipeOnlyOpensTheActions() {
        try (Screen s = new Screen(CHAT, NativeInboxViewTest.FIRST)) {
            LinearLayout row = s.h.row(0, null);
            touch(row, MotionEvent.ACTION_DOWN, 180, 40, 0);
            touch(row, MotionEvent.ACTION_MOVE, 130, 40, 50);
            check(row.getChildAt(0).getTranslationX() == -50 && row.getTranslationX() == 0, "the contents follow");
            touch(row, MotionEvent.ACTION_UP, 130, 40, 100);
            check(row.getChildAt(0).getTranslationX() == 0 && s.phone.did.isEmpty(), "half a swipe returns");
            swipe(row, 180, 90, 0);
            check(s.phone.did.equals(Arrays.asList("menu " + THREAD)), "the long press menu: " + s.phone.did);
            check(row.getChildAt(0).getTranslationX() == 0, "and the row is back");
            s.phone.did.clear();
            swipe(row, 60, 180, 0);
            check(s.phone.did.isEmpty(), "toward the end does nothing");
            touch(row, MotionEvent.ACTION_DOWN, 180, 40, 0);
            touch(row, MotionEvent.ACTION_MOVE, 90, 40, 400);
            touch(row, MotionEvent.ACTION_UP, 90, 40, 450);
            check(s.phone.did.isEmpty(), "a held press belongs to the long press");
            touch(row, MotionEvent.ACTION_DOWN, 180, 40, 0);
            touch(row, MotionEvent.ACTION_MOVE, 100, 40, 50);
            row.dispatchTouchEvent(new MotionEvent(MotionEvent.ACTION_MOVE, 90, 40, 60, 2));
            touch(row, MotionEvent.ACTION_UP, 90, 40, 100);
            check(s.phone.did.isEmpty() && row.getChildAt(0).getTranslationX() == 0, "a second finger ends it");
            swipe(row, 180, 90, 0);
            s.h.row(1, row);
            check(row.getChildAt(0).getTranslationX() == 0, "a recycled row is in place");
        }
    }

    private static void aSwipeLeavesScrollingAndTheEdges() {
        try (Screen s = new Screen(CHAT)) {
            LinearLayout row = s.h.row(0, null);
            swipe(row, 180, 90, 100);
            check(s.phone.did.isEmpty() && row.getChildAt(0).getTranslationX() == 0, "mostly vertical scrolls");
            touch(row, MotionEvent.ACTION_DOWN, 180, 40, 0);
            touch(row, MotionEvent.ACTION_MOVE, 170, 90, 30);
            touch(row, MotionEvent.ACTION_MOVE, 70, 60, 60);
            touch(row, MotionEvent.ACTION_UP, 70, 60, 90);
            check(s.phone.did.isEmpty(), "a drag that set off downward stays a scroll");
            swipe(row, 230, 120, 0);
            check(s.phone.did.isEmpty(), "the end edge belongs to the system");
            swipe(row, 30, -80, 0);
            check(s.phone.did.isEmpty(), "so does the start edge");
        }
    }

    private static void aRightToLeftSwipeGoesTheOtherWay() {
        try (Screen s = new Screen(CHAT)) {
            LinearLayout row = s.h.row(0, null);
            row.setLayoutDirection(View.LAYOUT_DIRECTION_RTL);
            swipe(row, 180, 90, 0);
            check(s.phone.did.isEmpty(), "leftward is toward the end here");
            swipe(row, 60, 150, 0);
            check(s.phone.did.equals(Arrays.asList("menu " + THREAD)), "rightward opens: " + s.phone.did);
        }
    }

    private static void talkBackHasTheActions() {
        NativeInbox.Message sealed = new NativeInbox.Message("e1", "sealed", "peer", "words", 5, null, null, null,
                true, 0);
        try (Screen s = new Screen(CHAT, sealed)) {
            LinearLayout row = s.h.row(0, null);
            AccessibilityNodeInfo node = new AccessibilityNodeInfo();
            row.onInitializeAccessibilityNodeInfo(node);
            List<String> labels = new ArrayList<>();
            for (AccessibilityNodeInfo.AccessibilityAction one : node.getActionList())
                labels.add(one.getLabel().toString());
            check(labels.equals(Arrays.asList("Mute", "Mark as unread", "Archive", "Delete chat")),
                    "actions " + labels);
            for (AccessibilityNodeInfo.AccessibilityAction one : node.getActionList())
                check(row.performAccessibilityAction(one.getId(), null), "handled");
            check(s.phone.did.equals(Arrays.asList("MUTE " + THREAD, "MARK " + THREAD, "ARCHIVE " + THREAD,
                    "DELETE " + THREAD)), "each asks for its own: " + s.phone.did);
            LinearLayout other = s.h.row(1, null);
            node = new AccessibilityNodeInfo();
            other.onInitializeAccessibilityNodeInfo(node);
            labels.clear();
            for (AccessibilityNodeInfo.AccessibilityAction one : node.getActionList())
                labels.add(one.getLabel().toString());
            check(labels.equals(Arrays.asList("Mute", "Mark as unread", "Delete chat")),
                    "an encrypted chat has delete and no archive: " + labels);

            // The same row in the Archived list brings the chat back instead, under its own name.
            s.h.view.showList(NativeInboxController.ThreadList.ARCHIVED);
            s.h.drain();
            s.h.complete(null, null, NativeInboxViewTest.page(null, CHAT));
            s.phone.did.clear();
            LinearLayout away = s.h.row(0, null);
            node = new AccessibilityNodeInfo();
            away.onInitializeAccessibilityNodeInfo(node);
            labels.clear();
            for (AccessibilityNodeInfo.AccessibilityAction one : node.getActionList())
                labels.add(one.getLabel().toString());
            check(labels.equals(Arrays.asList("Mute", "Mark as unread", "Unarchive", "Delete chat")),
                    "archived actions " + labels);
            check(away.performAccessibilityAction(node.getActionList().get(2).getId(), null)
                    && s.phone.did.equals(Arrays.asList("UNARCHIVE " + THREAD)), "asks to unarchive: " + s.phone.did);
        }
    }

    /** How many times the rows are laid out when the list asks for it now. */
    private static int laid(Screen s, int height) {
        int before = s.h.rows.layoutsForTest();
        s.h.rows.layout(0, 0, 400, height);
        return s.h.rows.layoutsForTest() - before;
    }

    private static void theRowsWaitForAFingerAtRest() {
        try (Screen s = new Screen(CHAT, NativeInboxViewTest.FIRST)) {
            check(laid(s, 600) == 1, "as usual without a finger");
            touch(s.h.rows, MotionEvent.ACTION_DOWN, 100, 300, 0);
            check(laid(s, 600) == 0, "not under a finger, which would end its long press");
            touch(s.h.rows, MotionEvent.ACTION_MOVE, 104, 303, 100);
            check(laid(s, 600) == 0, "a finger is never quite still");
            touch(s.h.rows, MotionEvent.ACTION_UP, 104, 303, 200);
            check(laid(s, 600) == 0, "nor before the click the row has posted");
            s.h.rows.runPosted();
            check(laid(s, 600) == 1, "then what waited is shown");

            touch(s.h.rows, MotionEvent.ACTION_DOWN, 100, 300, 1000);
            touch(s.h.rows, MotionEvent.ACTION_MOVE, 100, 280, 1050);
            check(laid(s, 600) == 1, "scrolling is not resting");
            touch(s.h.rows, MotionEvent.ACTION_UP, 100, 280, 1100);

            touch(s.h.rows, MotionEvent.ACTION_DOWN, 100, 300, 2000);
            check(laid(s, 500) == 1, "a list of another size is laid out");
            touch(s.h.rows, MotionEvent.ACTION_CANCEL, 100, 300, 2100);
            s.h.rows.runPosted();

            touch(s.h.rows, MotionEvent.ACTION_DOWN, 100, 300, 3000);
            check(laid(s, 500) == 0 && s.h.rows.runDelayed(), "it does not wait for ever");
            check(laid(s, 500) == 1, "a forgotten finger lets go");
            touch(s.h.rows, MotionEvent.ACTION_UP, 100, 300, 9000);

            touch(s.h.rows, MotionEvent.ACTION_DOWN, 100, 300, 10000);
            s.h.row(0, null).performClick();
            s.h.drain();
            s.h.complete(THREAD, null, new NativeInbox.Page(new NativeInbox.Message[] {text("m1", false, null)},
                    null, null, 0));
            check(s.h.rows.getChildCount() > 0 && laid(s, 500) > 0, "another screen never waits");
        }
    }

    private static void pull(Screen s, float to) {
        touch(s.h.rows, MotionEvent.ACTION_DOWN, 100, 100, 0);
        touch(s.h.rows, MotionEvent.ACTION_MOVE, 100, 130, 30);
        touch(s.h.rows, MotionEvent.ACTION_MOVE, 100, to, 60);
        touch(s.h.rows, MotionEvent.ACTION_UP, 100, to, 90);
    }

    private static void aPullReadsTheListAgain() {
        try (Screen s = new Screen(CHAT)) {
            check(s.sign().getVisibility() == View.GONE, "idle and hidden");
            int reads = s.h.reads;
            pull(s, 160);
            check(s.h.reads == reads && s.sign().getVisibility() == View.GONE, "a short pull does nothing");
            pull(s, 260);
            s.h.complete(null, null, NativeInboxViewTest.page(null, CHAT));
            check(s.h.reads == reads + 1, "the saved list is read again");
            check(s.phone.did.isEmpty(), "nothing is asked of the server: " + s.phone.did);
            check(PullRefresh.WAITING.contentEquals(s.sign().getText()) && s.sign().getVisibility() == View.VISIBLE,
                    "the sign says so");
            pull(s, 260);
            check(s.h.reads == reads + 1, "not a second one meanwhile");
            check(s.sign().runDelayed() && s.sign().getVisibility() == View.GONE, "then goes");
        }
    }

    private static void aPullWithoutAConnectionTriesItAgain() {
        try (Screen s = new Screen(CHAT)) {
            s.phone.online = false;
            s.phone.lost = true;
            pull(s, 260);
            check(s.phone.did.equals(Arrays.asList("reconnect")), "the wait is cut short: " + s.phone.did);
            check(PullRefresh.CONNECTING.contentEquals(s.sign().getText()), "says " + s.sign().getText());
            pull(s, 260);
            check(s.phone.did.size() == 1, "once while the sign is up");
            check(s.sign().runDelayed() && s.sign().getVisibility() == View.GONE, "then goes");
            s.phone.lost = false;
            pull(s, 260);
            check(PullRefresh.OFFLINE.contentEquals(s.sign().getText()), "nothing to try: " + s.sign().getText());
        }
    }

    private static void savedChatsStayOnScreenAsTheConnectionChanges() {
        try (Screen s = new Screen(CHAT)) {
            s.phone.online = false;
            s.h.view.refreshSend();
            check(s.h.banner.getVisibility() == View.VISIBLE && "Offline".contentEquals(s.h.banner.getText()),
                    "Chats tells the reader these are saved rows");
            check(s.h.adapter.getItem(0) == CHAT && s.h.retry.getVisibility() == View.GONE,
                    "no read error or lost rows while offline");
            s.open(text("one", false, null));
            check(!"Offline".contentEquals(s.h.banner.getText()), "the conversation keeps its own heading");
            s.h.view.back();
            s.settle();
            check("Offline".contentEquals(s.h.banner.getText()), "return to the offline list");
            s.phone.online = true;
            s.h.view.refreshSend();
            check(s.h.banner.getVisibility() == View.GONE && s.h.adapter.getItem(0) == CHAT,
                    "the offline notice disappears in place");
        }
    }

    private static void aPullNeedsTheTopOfTheChatList() {
        try (Screen s = new Screen(CHAT, NativeInboxViewTest.FIRST)) {
            touch(s.h.rows, MotionEvent.ACTION_DOWN, 100, 100, 0);
            touch(s.h.rows, MotionEvent.ACTION_MOVE, 200, 130, 30);
            touch(s.h.rows, MotionEvent.ACTION_UP, 200, 260, 60);
            check(s.phone.did.isEmpty(), "sideways is not a pull");
            s.h.rows.setSelectionFromTop(1, 0);
            pull(s, 260);
            check(s.phone.did.isEmpty(), "nor is scrolling back up the list");
        }
        try (Screen s = new Screen(CHAT).open(text("m1", false, null))) {
            pull(s, 260);
            check(s.sign().getVisibility() == View.GONE, "a chat has no pull");
        }
    }

    private static NativeInbox.Message unreadChat(int count) {
        NativeInbox.Message chat = new NativeInbox.Message(THREAD, THREAD, "peer", "words", 1000,
                null, null, "Chat", false, count, "Peer", true);
        chat.firstUnread = "begin";
        return chat;
    }

    private static void unreadChatsOpenAtTheirFirstUnreadMessage() {
        NativeInbox.Message first = text("begin", false, null), last = text("last", false, null);
        try (Screen s = new Screen(unreadChat(2))) {
            s.h.row(0, null).performClick();
            s.h.drain();
            s.h.complete(THREAD, null, NativeInboxViewTest.page(null, last, first, text("old", false, null)));
            s.h.anchor(s.h.adapter.find("begin"), 0);
            LinearLayout row = s.row("begin", null);
            check("Unread messages".contentEquals(((TextView) row.getChildAt(0)).getText()),
                    "unread boundary within a run");
            check(((TextView) s.row("last", row).getChildAt(0)).getVisibility() == View.GONE,
                    "recycling cannot move the boundary");
            s.h.view.back();
            s.h.drain();
            check(s.h.controller.state().firstUnread == null, "leaving the chat retires its divider");
            s.h.view.openAtNewest(THREAD);
            s.h.drain();
            check(s.h.controller.state().firstUnread == null, "a notification opens at the newest");
        }
        try (Screen s = new Screen(unreadChat(10))) {
            s.h.row(0, null).performClick();
            s.h.drain();
            s.h.complete(THREAD, null, new NativeInbox.Page(new NativeInbox.Message[]{first}, null, "more", 0));
            check("begin".equals(s.h.requestedMessage), "jump directly past a page of unread messages");
            check(((TextView) s.row("begin", null).getChildAt(0)).getText().toString().endsWith("\nUnread messages"),
                    "a date and the boundary can share the line");
            s.h.view.openAtNewest(THREAD);
            s.h.drain();
            s.h.complete(THREAD, null, NativeInboxViewTest.page("older", last));
            check(s.h.requestedMessage == null && s.h.worker.isEmpty()
                    && s.h.controller.state().selectedMessageId == null, "going to the end never reopens the boundary");
        }
        try (Screen s = new Screen(unreadChat(2))) {
            s.h.row(0, null).performClick();
            s.h.drain();
            s.h.complete(THREAD, null, NativeInboxViewTest.page("older", last));
            check("begin".equals(s.h.controller.state().selectedMessageId), "intervening messages can push it off the page");
            s.h.complete(THREAD, null, NativeInbox.Page.failure(NativeInbox.Error.READ_FAILED));
            s.h.complete(THREAD, null, NativeInboxViewTest.page("older", last));
            check(s.h.worker.isEmpty() && s.h.controller.state().firstUnread == null
                    && s.h.retry.getVisibility() == View.GONE, "an expired boundary falls back once");
        }
    }

    private static void aChatOpenedFromASearchIsKept() {
        try (Screen s = new Screen(CHAT)) {
            s.h.row(0, null).performClick();
            check(s.phone.recent.isEmpty(), "the unfiltered list is not a search");
        }
        try (Screen s = new Screen(CHAT)) {
            s.h.search.typeForTest("zo");
            s.h.drain();
            s.h.complete(null, null, NativeInboxViewTest.page(null, CHAT));
            s.h.row(0, null).performClick();
            check(s.phone.recent.equals(Arrays.asList(THREAD)), "the chat, not the words: " + s.phone.recent);
        }
    }

    private static TextView recentRow(Screen s, int index, int child) {
        LinearLayout column = (LinearLayout) s.panel().getChildAt(0);
        return index < 0 ? (TextView) ((LinearLayout) column.getChildAt(0)).getChildAt(child)
                : (TextView) ((LinearLayout) ((LinearLayout) column.getChildAt(index + 1)).getChildAt(0))
                        .getChildAt(1);
    }

    private static View recentButton(Screen s, int index, int child) {
        LinearLayout column = (LinearLayout) s.panel().getChildAt(0);
        return ((LinearLayout) column.getChildAt(index + 1)).getChildAt(child);
    }

    private static void theRecentSearchesStandWhereTheListIs() {
        try (Screen s = new Screen(CHAT)) {
            s.phone.recent.addAll(Arrays.asList("a", "b", "c"));
            check(s.panel().getVisibility() == View.GONE && s.h.rows.getVisibility() == View.VISIBLE, "not at first");
            s.h.search.focusForTest(true);
            check(s.panel().getVisibility() == View.GONE, "focus alone is not asking");
            s.h.search.performClick();
            check(s.panel().getVisibility() == View.VISIBLE && s.h.rows.getVisibility() == View.INVISIBLE, "shown");
            check("Name of a".contentEquals(recentRow(s, 0, 0).getText()), "named from this device");
            InitialDrawable circle = (InitialDrawable) ((LinearLayout) recentButton(s, 0, 0)).getChildAt(0).getBackground();
            check(circle.letter.equals("N") && circle.color == NativeInboxAdapter.avatarColor("a"),
                    "the circle is the chat list's own");
            recentButton(s, 1, 1).performClick();
            check(s.phone.recent.equals(Arrays.asList("a", "c")), "one removed: " + s.phone.recent);
            s.h.view.back();
            check(s.panel().getVisibility() == View.GONE && s.h.exits == 0, "back closes it first");
            s.h.search.performClick();
            s.h.search.typeForTest("z");
            check(s.panel().getVisibility() == View.GONE && s.h.rows.getVisibility() == View.VISIBLE,
                    "typing shows the list");
            s.h.search.typeForTest("");
            check(s.panel().getVisibility() == View.VISIBLE, "and clearing the box shows them again");
            recentRow(s, -1, 1).performClick();
            check(s.phone.recent.isEmpty() && s.panel().getVisibility() == View.GONE
                    && s.h.rows.getVisibility() == View.VISIBLE, "cleared");
            s.phone.recent.add("b");
            s.h.drain();
            s.h.search.performClick();
            recentButton(s, 0, 0).performClick();
            s.h.drain();
            check(s.panel().getVisibility() == View.GONE && s.phone.recent.equals(Arrays.asList("b")),
                    "one opened is closed away");
            check("Name of b".contentEquals(s.h.title.getText()), "the chat opens: " + s.h.title.getText());
        }
    }

    private static void aNewGroupOpensUnderTheDetails() {
        try (Screen s = new Screen(CHAT)) {
            s.phone.opens.accept("new-group");
            s.h.drain();
            check("Name of new-group".contentEquals(s.h.title.getText()), "opened " + s.h.title.getText());
        }
    }
}
