package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.view.MotionEvent;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.function.Consumer;

/** Jumping to a message inside a signed-in chat, and the way back to its newest one. */
public final class JumpInChatTest {
    private static final String THREAD = NativeInboxViewTest.SECOND.threadId;
    private static final String OLDER_CURSOR = "older", NEWER_CURSOR = "newer", NEWEST_CURSOR = "newest";
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    public static void main(String[] args) {
        loadedQuoteStaysInTheChat();
        removedAnimationsOnlyLight();
        loadedPinStaysAndOlderPagingGoesOn();
        aWindowLooksLikeTheChat();
        aPinWindowGoesBackToWhereTheReaderWas();
        aTurnedPhoneKeepsTheWindowAndItsWayBack();
        aWindowFollowsChangesAndGuardsItsRows();
        messagesThatComeBetweenKeepTheWindowsPlace();
        aWindowFillsWhatIsMissingAroundIt();
        aWindowEndsWhereMessagesAreMissing();
        theNewestEndOfAWindowIsTheChat();
        sendingReturnsToTheNewest();
        oneBubbleFromTapToSaved();
        aReaderFurtherUpIsNotMovedByTheHandOver();
        aConfirmedMessageThatNeverComesLeavesWords();
        aRefusedOrUnknownSendKeepsItsWords();
        arrowButtonCountsWhatArrived();
        arrowFallsTheLastStretch();
        arrowButtonTouches();
        notificationEndsAtTheNewest();
        headerLine();
        System.out.println("PASS " + assertions + " jump in chat assertions.");
    }

    private static NativeInbox.Message said(String id, String sender, long at) {
        return new NativeInbox.Message(id, THREAD, sender, "words " + id, at);
    }

    private static NativeInbox.Message answer(String id, String sender, long at, NativeInbox.Message to) {
        return new NativeInbox.Message(id, THREAD, sender, "words " + id, at, null, null, null, false, -1, null,
                false, NativeInbox.KIND_TEXT, false, false, null, NativeInboxCompose.Reply.from(to));
    }

    /** Newest first: m{count} down to m1, the newest quoting {@code quoted} when given. */
    private static NativeInbox.Message[] run(int count, NativeInbox.Message quoted) {
        NativeInbox.Message[] rows = new NativeInbox.Message[count];
        for (int i = 0; i < count; i++) {
            int n = count - i;
            rows[i] = i == 0 && quoted != null ? answer("m" + n, "peer", n * 1000L, quoted)
                    : said("m" + n, "peer", n * 1000L);
        }
        return rows;
    }

    private static NativeInbox.Page page(String older, String newer, NativeInbox.Message... newestFirst) {
        return new NativeInbox.Page(newestFirst, older, newer, 0);
    }

    /** A signed-in chat, open for sending, with its newest page read. */
    private static final class Chat implements AutoCloseable {
        final NativeInboxViewTest.ScriptedSender session = new NativeInboxViewTest.ScriptedSender();
        final List<String> did = new ArrayList<>();
        Consumer<NativeInbox.Message> showInChat;
        /** What the server is asked about the rows around a window, and what it says. */
        final List<String> asked = new ArrayList<>();
        long[] around;
        /** How many times the newest message had been reported as seen when a window was opened. */
        long seen;

        long reported() { return did.stream().filter(one -> one.startsWith("viewed")).count(); }
        final NativeInboxViewTest.Inbox h;

        Chat(NativeSendFlow.Kind kind, NativeInbox.Page newest) {
            NativeInboxViewTest.senderForNext = session;
            NativeInboxViewTest.featuresForNext = new NativeInboxView.Features() {
                public void avatar(TextView view, String thread) {}
                public void openMedia(NativeInbox.Message row) {}
                public void pick(String thread, NativeSendBar bar) {}
                public int accent(String thread) { return Palette.LIGHT.outgoing; }
                public void details(String thread, Runnable refresh, Runnable search) {}
                public void dispose() {}
                public boolean supportsRemoval() { return true; }
                public void removalKind(String thread, java.util.function.IntConsumer ready) { ready.accept(1); }
                public void removeMessage(NativeInbox.Message row, boolean deviceOnly) { did.add("remove " + row.id); }
                public void pinMessage(NativeInbox.Message row, boolean pin) { did.add("pin " + row.id); }
                public void viewed(String thread, String messageId) { did.add("viewed " + messageId); }
                public long[] around(String thread, long top, long at, long bottom) {
                    if (at > 0) asked.add(top + " " + at + " " + bottom);
                    return around;
                }
                public void jumps(Consumer<NativeInbox.Message> value) { showInChat = value; }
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
            session.checks.remove(0).accept(kind);
            settle();
        }

        Chat(NativeInbox.Message... newestFirst) {
            this(NativeSendFlow.Kind.PLAIN, page(OLDER_CURSOR, null, newestFirst));
        }

        /** The layout after a change, and what the list does once it has been laid out. */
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

        boolean lit(String id) { return row(id).getBackgroundColor() == Palette.LIGHT.selection; }

        TextView identity(String id) { return (TextView) row(id).getChildAt(1); }

        void quote(String id) {
            check(((TextView) row(id).getChildAt(2)).performClick(), "the quote of " + id + " can be pressed");
            h.drain();
        }

        /** The reader puts this row at the top of the screen. */
        void scrollTo(String id) {
            h.rows.setSelectionFromTop(at(id), 0);
            settle();
        }

        EditBox input() { return new EditBox(this); }

        String banner() {
            return h.banner.getVisibility() == View.VISIBLE ? h.banner.getText().toString() : "";
        }

        /** A change arrives; a window is read again from its message and its newest row. */
        void change() {
            NativeInbox.Changes.publish("/fixture/inbox.sqlite", "local-owner");
            h.drain();
        }

        @Override public void close() {
            ValueAnimator.enabledForTest = true;
            h.close();
        }
    }

    /** The composer's box and its send button, wherever the chat tools' buttons put them. */
    private static final class EditBox {
        android.widget.EditText box;
        TextView send;

        EditBox(Chat chat) {
            find((View) NativeInboxViewTest.part(chat.h.rootView, 7));
        }

        private void find(View view) {
            if (view instanceof android.widget.EditText && box == null) box = (android.widget.EditText) view;
            else if (view instanceof TextView && "Send".contentEquals(((TextView) view).getText())) send = (TextView) view;
            if (!(view instanceof android.view.ViewGroup)) return;
            android.view.ViewGroup group = (android.view.ViewGroup) view;
            for (int i = 0; i < group.getChildCount(); i++) find(group.getChildAt(i));
        }
    }

    private static void loadedQuoteStaysInTheChat() {
        NativeInbox.Message two = said("m2", "peer", 2000);
        try (Chat chat = new Chat(run(30, two))) {
            chat.input().box.setText("half a thought");
            int reads = chat.h.reads;
            NativeInboxController.State before = chat.state();
            chat.quote("m30");
            check(chat.state() == before && chat.h.worker.isEmpty() && chat.h.reads == reads, "no new state and no read");
            check(chat.h.rows.glidedToForTest() == chat.at("m2"), "scrolled to the original");
            check(chat.lit("m2") && !chat.lit("m3"), "which alone is lit");
            check("half a thought".contentEquals(chat.input().box.getText()) && chat.session.sent.isEmpty(),
                    "the composer is as it was");
            ValueAnimator fade = ValueAnimator.lastForTest;
            check(fade.isRunning() && fade.getStartDelay() + fade.getDuration() == 1500, "for a second and a half");
            fade.advanceForTest(1);
            check(!chat.lit("m2"), "it fades");
            check(chat.h.rows.runDelayed() && !chat.lit("m2") && !fade.isRunning(), "and goes out");
            chat.h.view.back();
            chat.h.drain();
            check(chat.state().screen == NativeInboxController.Screen.THREADS, "Back leaves the chat");
        }
    }

    private static void removedAnimationsOnlyLight() {
        try (Chat chat = new Chat(run(30, said("m2", "peer", 2000)))) {
            ValueAnimator.enabledForTest = false;
            ValueAnimator.lastForTest = null;
            chat.quote("m30");
            chat.settle();
            check(chat.h.rows.glidedToForTest() == -1, "no motion");
            check(chat.h.rows.getFirstVisiblePosition() == chat.at("m2"), "there at once");
            check(chat.lit("m2") && ValueAnimator.lastForTest == null, "lit without a fade");
            chat.h.rows.runDelayed();
            check(!chat.lit("m2"), "and then not");
        }
    }

    private static void loadedPinStaysAndOlderPagingGoesOn() {
        try (Chat chat = new Chat(run(30, null))) {
            // Far up, and loaded by an older page: not only the first page counts.
            chat.scrollTo("m1");
            chat.h.complete(THREAD, OLDER_CURSOR, page("older still", null, said("a2", "peer", 20), said("a1", "peer", 10)));
            chat.settle();
            chat.scrollTo("m30");
            chat.settle();
            // Older rows are already on their way, from when the reader was at the top.
            NativeInboxController.State before = chat.state();
            int reads = chat.h.reads, due = chat.h.worker.size();
            chat.showInChat.accept(said("a2", "peer", 20));
            check(chat.state() == before && chat.lit("a2") && chat.h.worker.size() == due && chat.h.reads == reads,
                    "shown where it is, with no read of its own");
            check(due == 1, "the older read goes on");
            chat.h.complete(THREAD, "older still", page(null, null, said("z", "peer", 1)));
            chat.settle();
            check(chat.h.adapter.find("z") == 0 && chat.h.adapter.getCount() == 33, "and arrives");
        }
    }

    /** A chat whose newest message quotes one that is not loaded, and the window it opens. */
    private static Chat window(NativeSendFlow.Kind kind, NativeInbox.Message... around) {
        NativeInbox.Message far = said("far", "peer", 100);
        NativeInbox.Message[] newest = run(30, far);
        Chat chat = new Chat(kind, page(OLDER_CURSOR, null, newest));
        chat.seen = chat.reported();
        chat.quote("m30");
        check(chat.state().selectedMessageId.equals("far") && chat.h.worker.size() == 1, "a window is read");
        NativeInbox.Message[] rows = around.length > 0 ? around : new NativeInbox.Message[] {
                said("far", "peer", 100), said("near", "local-owner", 90)};
        chat.h.complete(THREAD, null, page(null, NEWER_CURSOR, rows));
        chat.settle();
        // The window ends at its message, so the rows after it are asked for at once.
        chat.h.complete(THREAD, NEWER_CURSOR, page(null, NEWEST_CURSOR, later()));
        chat.settle();
        check(chat.h.worker.isEmpty(), "enough is loaded ahead");
        return chat;
    }

    /** Twenty messages after the window's own, newest first. */
    private static NativeInbox.Message[] later() {
        NativeInbox.Message[] rows = new NativeInbox.Message[20];
        for (int i = 0; i < rows.length; i++) rows[i] = said("later" + (20 - i), "peer", 220 - i);
        return rows;
    }

    private static void aWindowLooksLikeTheChat() {
        try (Chat chat = window(NativeSendFlow.Kind.PLAIN)) {
            check(chat.lit("far") && !chat.lit("near"), "the message is lit");
            check(chat.h.rows.getFirstVisiblePosition() == chat.at("far")
                    && chat.h.rows.getChildAt(0).getTop() == chat.h.rows.getHeight() / 4 + chat.h.rows.getListPaddingTop(),
                    "and a quarter down the screen once later rows are there: " + chat.h.rows.getChildAt(0).getTop());
            check("peer".contentEquals(chat.identity("far").getText()), "its sender line is the usual one");
            check(chat.h.latest.getVisibility() == View.GONE && chat.h.match.getVisibility() == View.GONE
                    && chat.h.find.getVisibility() == View.GONE, "no search words or buttons");
            check(!chat.banner().contains("newer") && !chat.banner().contains("loaded"), "no count: " + chat.banner());
            check(NativeInboxViewTest.part(chat.h.rootView, 7).getVisibility() == View.VISIBLE && chat.input().box.isEnabled(),
                    "the composer stays");
            check(chat.h.adapter.find("later20") >= 0, "rows still load toward the newest");
            check(chat.h.down.getVisibility() == View.VISIBLE, "with the arrow to it");
            chat.h.rows.runDelayed();
            check(!chat.lit("far"), "the light goes out");
            chat.settle();
            check(!chat.lit("far"), "and is not lit again");
            check(chat.reported() == chat.seen, "nothing is marked read: " + chat.did);
            chat.h.view.back();
            chat.settle();
            check(chat.state().selectedMessageId == null && chat.state().screen == NativeInboxController.Screen.HISTORY
                    && chat.h.adapter.find("m30") >= 0 && chat.h.worker.isEmpty(), "Back returns to where the reader was");
        }
    }

    private static void aPinWindowGoesBackToWhereTheReaderWas() {
        try (Chat chat = new Chat(NativeSendFlow.Kind.PLAIN, page(null, null, run(30, null)))) {
            chat.scrollTo("m5");
            chat.showInChat.accept(said("far", "peer", 100));
            chat.h.drain();
            chat.h.complete(THREAD, null, page(null, NEWER_CURSOR, said("far", "peer", 100)));
            chat.settle();
            chat.h.complete(THREAD, NEWER_CURSOR, page(null, NEWEST_CURSOR, later()));
            chat.settle();
            check("far".equals(chat.state().selectedMessageId) && chat.lit("far"), "a window for an unloaded pin");
            chat.h.view.back();
            chat.settle();
            check(chat.state().selectedMessageId == null && chat.h.worker.isEmpty()
                    && chat.h.rows.getFirstVisiblePosition() == chat.at("m5"), "Back is where the reader was");
        }
    }

    private static void aTurnedPhoneKeepsTheWindowAndItsWayBack() {
        try (Chat chat = window(NativeSendFlow.Kind.PLAIN)) {
            NativeInboxController.SavedState saved = chat.h.view.saveState();
            chat.h.view.dispose();
            NativeInboxViewTest.senderForNext = chat.session;
            try (NativeInboxViewTest.Inbox turned = new NativeInboxViewTest.Inbox(saved)) {
                NativeInboxViewTest.senderForNext = null;
                turned.rows.runPosted();
                turned.drain();
                check("far".equals(turned.controller.state().selectedMessageId) && turned.adapter.find("far") >= 0
                        && turned.worker.isEmpty(), "the same window, without a read");
                check(turned.latest.getVisibility() == View.GONE && turned.down.getVisibility() == View.VISIBLE,
                        "still looking like the chat");
                turned.view.back();
                turned.drain();
                check(turned.controller.state().selectedMessageId == null && turned.adapter.find("m30") >= 0,
                        "Back is still the chat");
            }
        }
    }

    private static NativeInbox.Message[] both(NativeInbox.Message[] first, NativeInbox.Message... then) {
        NativeInbox.Message[] all = Arrays.copyOf(first, first.length + then.length);
        System.arraycopy(then, 0, all, first.length, then.length);
        return all;
    }

    private static void aWindowFollowsChangesAndGuardsItsRows() {
        NativeInbox.Message mine = said("near", "local-owner", 90);
        try (Chat chat = window(NativeSendFlow.Kind.PLAIN, said("far", "peer", 100), mine)) {
            ((TextView) chat.row("near").getChildAt(4)).performLongClick();
            check(chat.h.button("Reply") != null && chat.h.button("Edit") != null && chat.h.button("Unsend") != null
                    && chat.h.button("❤️") != null, "a held message offers what it does in the chat");
            check(chat.h.down.getVisibility() == View.GONE, "the arrow hides while a message is held");
            NativeInbox.Message unsent = new NativeInbox.Message("near", THREAD, "local-owner", "", 90, null, null,
                    null, false, -1, null, false, NativeInbox.KIND_TEXT, false, true, null, null);
            chat.change();
            // Read again from the window's message and from its newest row: the same rows, as they are now.
            chat.h.pages(THREAD, page(null, NEWER_CURSOR, said("far", "peer", 100)),
                    page(null, NEWEST_CURSOR, both(later(), said("far", "peer", 100), unsent)));
            check("later20".equals(chat.h.requestedMessage), "from the newest row shown");
            chat.settle();
            check(chat.h.overlay() == null, "an unsend closes what was offered for the old row");
            check(chat.state().selectedMessageId.equals("far") && chat.h.adapter.find("near") >= 0, "still the window");
            ((TextView) chat.row("far").getChildAt(4)).performLongClick();
            chat.h.tap("❤️");
            check(chat.session.sent.equals(Arrays.asList(THREAD + "|react|far|❤️")), "and reacts: " + chat.session.sent);
            // The request is answered, so that a further one would be allowed.
            chat.session.outcomes.put(1L, new NativeSendFlow.Outcome("unconfirmed", "timed_out", 0));
            chat.h.view.refreshSend();
            ((TextView) chat.row("far").getChildAt(4)).performLongClick();
            check(chat.h.button("Reply") != null && chat.h.button("❤️") != null, "offered again");
            chat.h.view.back();
            chat.settle();

            // The message is gone: the window ends, and its rows offer nothing that reaches the server.
            chat.change();
            chat.h.complete(THREAD, null, NativeInbox.Page.failure(NativeInbox.Error.READ_FAILED));
            chat.settle();
            check(chat.state().active().error != NativeInbox.Error.NONE && chat.h.retry.getVisibility() == View.VISIBLE,
                    "it says so");
            ((TextView) chat.row("far").getChildAt(4)).performLongClick();
            check(chat.h.button("Reply") == null && chat.h.button("Edit") == null && chat.h.button("❤️") == null
                    && chat.h.button("Pin") == null && chat.h.button("Remove") == null,
                    "nothing is offered on rows that may be gone");
            check(chat.session.sent.size() == 1 && chat.reported() == chat.seen, "nothing more left the device");
        }
    }

    /** Older history arrives in the middle of a window: more rows than it had stand between its ends. */
    private static void messagesThatComeBetweenKeepTheWindowsPlace() {
        try (Chat chat = window(NativeSendFlow.Kind.PLAIN)) {
            int top = chat.h.rows.getChildAt(0).getTop();
            NativeInbox.Message[] between = new NativeInbox.Message[30];
            for (int i = 0; i < between.length; i++) between[i] = said("between" + i, "peer", 190 - i);
            chat.change();
            chat.h.pages(THREAD, page(null, NEWER_CURSOR, said("far", "peer", 100)),
                    page("between", NEWEST_CURSOR, both(later(), between)),
                    page(OLDER_CURSOR, null, said("far", "peer", 100), said("near", "local-owner", 90)));
            chat.settle();
            check(chat.h.adapter.find("between29") >= 0 && chat.h.adapter.find("near") >= 0, "read down to its oldest row");
            check(chat.h.rows.getFirstVisiblePosition() == chat.at("far") && chat.h.rows.getChildAt(0).getTop() == top,
                    "and the message stands where it stood");
        }
    }

    private static void aWindowFillsWhatIsMissingAroundIt() {
        try (Chat chat = window(NativeSendFlow.Kind.PLAIN)) {
            chat.asked.clear();
            chat.around = new long[] {NativeHistory.LOADING, 90, 220};
            chat.h.view.refreshOlder(true);
            chat.settle();
            check(chat.asked.size() == 1 && chat.asked.get(0).startsWith("0 100 "), "asked once: " + chat.asked);
            chat.settle();
            check(chat.asked.size() == 1, "and waits");
            // The page came: the window is read again, a page deeper, and what is still missing is asked for.
            chat.around = new long[] {NativeHistory.LOADED, 90, 0};
            chat.h.view.refreshOlder(false);
            chat.settle();
            chat.around = new long[] {NativeHistory.STORED, 0, 0};
            chat.h.pages(THREAD, page(null, NEWER_CURSOR, said("far", "peer", 100)),
                    page(null, NEWEST_CURSOR, both(later(), said("far", "peer", 100), said("near", "local-owner", 90))));
            chat.settle();
            check(chat.asked.size() == 2, "the other way too: " + chat.asked);
            check(chat.h.rows.getFirstVisiblePosition() == chat.at("far"), "the message stays where it is");
            chat.settle();
            check(chat.asked.size() == 2 && chat.h.retry.getVisibility() == View.GONE, "nothing is missing");

            chat.around = new long[] {NativeHistory.FAILED, 90, 0};
            chat.h.view.refreshOlder(true);
            chat.settle();
            check(chat.asked.size() == 3 && "Couldn’t load more messages · Retry".contentEquals(chat.h.retry.getText())
                    && chat.h.retry.getVisibility() == View.VISIBLE, "a refusal is said, and not repeated");
            chat.around = new long[] {NativeHistory.STORED, 0, 0};
            chat.h.retry.performClick();
            chat.settle();
            check(chat.asked.size() == 4 && chat.h.retry.getVisibility() == View.GONE, "until asked again");
        }
    }

    /** Pictures of months later can be saved while the words between are not: they do not seem to follow. */
    private static void aWindowEndsWhereMessagesAreMissing() {
        try (Chat chat = window(NativeSendFlow.Kind.PLAIN)) {
            NativeInbox.Page target = page(null, NEWER_CURSOR, said("far", "peer", 100));
            NativeInbox.Message[] saved = both(later(), said("far", "peer", 100), said("near", "local-owner", 90));
            chat.around = new long[] {NativeHistory.LOADING, 95, 210};
            chat.h.view.refreshOlder(true);
            chat.settle();
            chat.settle();
            chat.h.pages(THREAD, target, page("older", null, saved));
            chat.settle();
            check(chat.h.adapter.find("later10") >= 0 && chat.h.adapter.find("later11") < 0
                    && chat.h.adapter.find("near") < 0, "only what is known to follow");
            chat.h.rows.setSelection(chat.h.adapter.getCount() - 1);
            chat.settle();
            check(chat.h.worker.isEmpty() && "far".equals(chat.state().selectedMessageId), "it waits at the edge");
            chat.around = new long[] {NativeHistory.LOADED, 0, 0};
            chat.h.view.refreshOlder(false);
            chat.settle();
            chat.h.pages(THREAD, target, page(null, NEWER_CURSOR, both(Arrays.copyOfRange(later(), 10, 20),
                    said("far", "peer", 100), said("near", "local-owner", 90))));
            chat.settle();
            check(chat.h.adapter.find("near") >= 0 && chat.h.worker.size() == 1, "and goes on once they are there");
            chat.h.complete(THREAD, NEWER_CURSOR, page(null, null, Arrays.copyOfRange(later(), 0, 10)));
            check(chat.h.adapter.find("later20") >= 0, "to the newest");
        }
    }

    private static void theNewestEndOfAWindowIsTheChat() {
        try (Chat chat = window(NativeSendFlow.Kind.PLAIN)) {
            chat.scrollTo("later15");
            chat.h.complete(THREAD, NEWEST_CURSOR, page(null, null, said("next2", "peer", 320), said("next1", "peer", 310)));
            chat.settle();
            check(chat.state().selectedMessageId != null, "still a window while the newest is out of view");
            chat.scrollTo("next2");
            chat.settle();
            check(chat.state().selectedMessageId == null && chat.h.worker.isEmpty(), "now the chat, without a read");
            check(chat.h.rows.getFirstVisiblePosition() == chat.at("next2"), "and without a jump");
            check(chat.h.down.getVisibility() == View.GONE && chat.h.newer.getVisibility() == View.GONE, "at the end");
            chat.h.view.back();
            chat.h.drain();
            check(chat.state().screen == NativeInboxController.Screen.THREADS, "Back leaves the chat");
        }
    }

    private static void sendingReturnsToTheNewest() {
        try (Chat chat = window(NativeSendFlow.Kind.PLAIN)) {
            chat.input().box.setText("sent from here");
            check(chat.input().send.performClick(), "sent");
            chat.settle();
            check(chat.session.sent.size() == 1 && chat.state().selectedMessageId == null
                    && chat.h.adapter.find("m30") >= 0, "the newest messages again");
            check(chat.h.rows.getFirstVisiblePosition() == chat.h.adapter.getCount() - 1, "at their end");
        }
        try (Chat chat = new Chat(run(30, null))) {
            chat.scrollTo("m3");
            chat.input().box.setText("sent from above");
            check(chat.input().send.performClick(), "sent");
            chat.settle();
            check(chat.h.rows.getFirstVisiblePosition() == chat.h.adapter.getCount() - 1, "scrolled down to it");
        }
    }

    private static Object field(Object of, String name) {
        try {
            java.lang.reflect.Field field = of.getClass().getDeclaredField(name);
            field.setAccessible(true);
            return field.get(of);
        } catch (ReflectiveOperationException e) { throw new AssertionError(e); }
    }

    /** The send bar's own views and flow, which the harness does not otherwise reach. */
    private static NativeSendFlow flowOf(Chat chat) {
        return (NativeSendFlow) field(field(chat.h.view, "sendBar"), "flow");
    }

    private static View barOf(Chat chat) { return (View) field(field(chat.h.view, "sendBar"), "root"); }

    private static TextView lineOf(Chat chat) { return (TextView) field(field(chat.h.view, "sendBar"), "line"); }

    private static void press(Chat chat, String words) {
        chat.input().box.setText(words);
        check(chat.input().send.performClick(), "pressed " + words);
        chat.settle();
    }

    /** The ring or check of the waiting row at the end of the list. */
    private static int lastMark(Chat chat) {
        LinearLayout row = chat.h.row(chat.h.adapter.getCount() - 1, null);
        return ((StateMark) row.getChildAt(5)).state();
    }

    private static boolean atEnd(Chat chat) {
        return chat.h.rows.getLastVisiblePosition() == chat.h.adapter.getCount() - 1;
    }

    /** The newest page again, with our message as the server saved it. */
    private static void arrives(Chat chat, NativeInbox.Message... newer) {
        NativeInbox.Message[] rows = new NativeInbox.Message[newer.length + 30];
        System.arraycopy(newer, 0, rows, 0, newer.length);
        System.arraycopy(run(30, null), 0, rows, newer.length, 30);
        chat.change();
        chat.h.complete(THREAD, null, page(OLDER_CURSOR, null, rows));
        chat.settle();
    }

    private static void oneBubbleFromTapToSaved() {
        try (Chat chat = new Chat(run(30, null))) {
            View.announced.clear();
            int saved = chat.h.adapter.getCount();
            press(chat, "on its way");
            check(chat.h.adapter.getCount() == saved + 1 && lastMark(chat) == StateMark.SENDING && atEnd(chat),
                    "one row more, at the end, with an empty ring");
            check(lineOf(chat).getVisibility() == View.GONE
                    && View.announced.equals(Arrays.asList("Sending\u2026")),
                    "nothing written; said once: " + View.announced);
            chat.session.outcomes.put(1L, new NativeSendFlow.Outcome("confirmed", null, 0));
            chat.h.view.refreshSend();
            chat.h.view.refreshSend();
            chat.settle();
            check(chat.h.adapter.getCount() == saved + 1 && lastMark(chat) == StateMark.SENT, "the same row, confirmed");
            check(lineOf(chat).getVisibility() == View.GONE
                    && View.announced.equals(Arrays.asList("Sending\u2026", "Sent")), "said once: " + View.announced);
            // Another message with the same words is not ours to take the row's place.
            chat.session.savedAs.put(1L, "m31");
            arrives(chat, new NativeInbox.Message("other", THREAD, "local-owner", "on its way", 31000));
            check(chat.h.adapter.getCount() == saved + 2 && chat.h.adapter.waiting().size() == 1,
                    "same words, another message: the row stays");
            arrives(chat, said("m31", "local-owner", 32000),
                    new NativeInbox.Message("other", THREAD, "local-owner", "on its way", 31000));
            check(chat.h.adapter.getCount() == saved + 2 && chat.h.adapter.waiting().isEmpty()
                    && chat.h.adapter.find("m31") >= 0 && atEnd(chat), "replaced by the saved message, still at the end");
            check(lineOf(chat).getVisibility() == View.GONE && View.announced.size() == 2
                    && !barOf(chat).runDelayed(), "nothing more to write, say or wait for");
        }
        // A page that already holds the saved message, before any news of the request.
        try (Chat chat = new Chat(run(30, null))) {
            int saved = chat.h.adapter.getCount();
            press(chat, "quick");
            chat.session.savedAs.put(1L, "m31");
            arrives(chat, said("m31", "local-owner", 31000));
            check(chat.h.adapter.getCount() == saved + 1 && chat.h.adapter.waiting().isEmpty()
                    && lineOf(chat).getVisibility() == View.GONE, "handed over while still sending");
        }
    }

    private static void aReaderFurtherUpIsNotMovedByTheHandOver() {
        try (Chat chat = new Chat(run(30, null))) {
            press(chat, "sent, then I read on");
            chat.scrollTo("m15");
            int first = chat.h.rows.getFirstVisiblePosition(), top = chat.h.rows.getChildAt(0).getTop();
            chat.session.outcomes.put(1L, new NativeSendFlow.Outcome("confirmed", null, 0));
            chat.h.view.refreshSend();
            chat.settle();
            chat.session.savedAs.put(1L, "m31");
            arrives(chat, said("m31", "local-owner", 31000));
            check(chat.h.adapter.waiting().isEmpty() && chat.h.rows.getFirstVisiblePosition() == first
                    && chat.h.rows.getChildAt(0).getTop() == top, "the reader stays put");
        }
        // From a window at an older place a send goes to the newest page, where its row waits.
        try (Chat chat = window(NativeSendFlow.Kind.PLAIN)) {
            press(chat, "from an older place");
            check(chat.state().selectedMessageId == null && chat.h.adapter.waiting().size() == 1 && atEnd(chat)
                    && lineOf(chat).getVisibility() == View.GONE, "the row is at the newest end");
        }
    }

    private static void aConfirmedMessageThatNeverComesLeavesWords() {
        try (Chat chat = new Chat(run(30, null))) {
            long[] now = { 0 };
            flowOf(chat).clock = () -> now[0];
            View.announced.clear();
            int saved = chat.h.adapter.getCount();
            press(chat, "never saved");
            chat.session.outcomes.put(1L, new NativeSendFlow.Outcome("confirmed", null, 0));
            chat.h.view.refreshSend();
            chat.settle();
            check(barOf(chat).runDelayed(), "a time limit is running");
            chat.settle();
            check(chat.h.adapter.getCount() == saved + 1, "which has not passed yet");
            now[0] = NativeSendFlow.SAVED_WAIT_MS;
            check(barOf(chat).runDelayed(), "asked again");
            chat.settle();
            check(chat.h.adapter.getCount() == saved && atEnd(chat), "the row goes, the reader stays at the end");
            check(lineOf(chat).getVisibility() == View.VISIBLE && "Sent".contentEquals(lineOf(chat).getText())
                    && lineOf(chat).getAccessibilityLiveRegion() == View.ACCESSIBILITY_LIVE_REGION_NONE
                    && View.announced.equals(Arrays.asList("Sending\u2026", "Sent")),
                    "the line says it, and it was spoken once: " + View.announced);
        }
    }

    private static void aRefusedOrUnknownSendKeepsItsWords() {
        for (String state : new String[]{"rejected", "not_sent", "unconfirmed"}) {
            try (Chat chat = new Chat(run(30, null))) {
                int saved = chat.h.adapter.getCount();
                press(chat, "ends badly");
                chat.session.outcomes.put(1L, new NativeSendFlow.Outcome(state, "not_connected", 0));
                chat.h.view.refreshSend();
                chat.settle();
                TextView line = lineOf(chat);
                int left = state.equals("unconfirmed") ? 1 : 0;
                check(chat.h.adapter.getCount() == saved + left && chat.h.adapter.waiting().size() == left && atEnd(chat),
                        state + ": in the chat when nobody knows, else back in the box");
                check(line.getVisibility() == View.VISIBLE && !"Sent".contentEquals(line.getText())
                        && line.getAccessibilityLiveRegion() == View.ACCESSIBILITY_LIVE_REGION_POLITE,
                        state + ": words, and they are read out");
            }
        }
    }

    private static void arrowButtonCountsWhatArrived() {
        try (Chat chat = new Chat(NativeSendFlow.Kind.PLAIN, page(null, null, run(30, null)))) {
            check(chat.h.down.getVisibility() == View.GONE, "not at the bottom");
            chat.scrollTo("m3");
            check(chat.h.down.getVisibility() == View.VISIBLE && "".contentEquals(chat.h.down.getText())
                    && "Scroll to latest message".contentEquals(chat.h.down.getContentDescription()),
                    "up in the chat: " + chat.h.down.getContentDescription());
            NativeInbox.Message[] more = new NativeInbox.Message[32];
            more[0] = said("m32", "peer", 32000);
            more[1] = said("m31", "local-owner", 31000);
            System.arraycopy(run(30, null), 0, more, 2, 30);
            chat.change();
            chat.h.complete(THREAD, null, page(null, null, more));
            chat.settle();
            check("↓ 1".contentEquals(chat.h.down.getText())
                    && "Scroll to latest message, 1 new message".contentEquals(chat.h.down.getContentDescription()),
                    "another's message counts, one's own does not: " + chat.h.down.getContentDescription());
            check(chat.did.stream().noneMatch(one -> one.equals("viewed m32")), "out of view is not seen");
            int reads = chat.h.reads;
            chat.h.down.performClick();
            chat.settle();
            check(chat.h.rows.getFirstVisiblePosition() == chat.h.adapter.getCount() - 1
                    && chat.h.down.getVisibility() == View.GONE && chat.h.reads == reads, "to the end, with no read");
        }
        try (Chat chat = window(NativeSendFlow.Kind.PLAIN)) {
            check("".contentEquals(chat.h.down.getText()), "a window knows no count");
            chat.h.down.performClick();
            chat.settle();
            check(chat.state().selectedMessageId == null && chat.h.worker.isEmpty()
                    && chat.h.rows.getFirstVisiblePosition() == chat.h.adapter.getCount() - 1
                    && chat.h.down.getVisibility() == View.GONE, "the arrow leaves a window for the newest");
        }
    }

    private static void arrowFallsTheLastStretch() {
        try (Chat chat = new Chat(run(30, null))) {
            chat.scrollTo("m3");
            int stops = chat.h.rows.stopsForTest();
            chat.h.down.performClick();
            check(chat.h.rows.stopsForTest() == stops + 1, "the momentum of a scroll ends with the tap");
            chat.settle();
            int last = chat.h.adapter.getCount() - 1, before = chat.h.rows.scrolledByForTest();
            check(chat.h.rows.getFirstVisiblePosition() == last && chat.h.down.getVisibility() == View.GONE,
                    "at the end, and the arrow gone, before anything moves");
            chat.h.rows.getViewTreeObserver().preDrawForTest();
            android.animation.ValueAnimator fall = android.animation.ValueAnimator.lastForTest;
            int way = before - chat.h.rows.scrolledByForTest();
            check(way > 0 && way < chat.h.rows.getHeight() && fall.isRunning() && fall.getDuration() <= 250,
                    "less than a screen, and short: " + way);
            fall.advanceForTest(0.5f);
            check(chat.h.rows.scrolledByForTest() == before - way + Math.round(way / 2f), "half way");
            fall.advanceForTest(1);
            check(chat.h.rows.scrolledByForTest() == before, "all the way");

            chat.scrollTo("m3");
            before = chat.h.rows.scrolledByForTest();
            android.animation.ValueAnimator.enabledForTest = false;
            chat.h.down.performClick();
            chat.settle();
            chat.h.rows.getViewTreeObserver().preDrawForTest();
            check(chat.h.rows.scrolledByForTest() == before && chat.h.rows.getFirstVisiblePosition() == last,
                    "with animations off it only jumps");
            android.animation.ValueAnimator.enabledForTest = true;

            chat.scrollTo("m3");
            chat.h.down.performClick();
            chat.settle();
            chat.h.rows.getViewTreeObserver().preDrawForTest();
            fall = android.animation.ValueAnimator.lastForTest;
            chat.h.rows.dispatchTouchEvent(new MotionEvent(MotionEvent.ACTION_DOWN, 5, 5, 0, 1));
            check(!fall.isRunning(), "a finger stops it");
        } finally {
            android.animation.ValueAnimator.enabledForTest = true;
        }
    }

    private static void arrowButtonTouches() {
        check(LatestButton.inCircle(24, 24, 48, 48) && LatestButton.inCircle(0, 24, 48, 48)
                && !LatestButton.inCircle(3, 3, 48, 48) && !LatestButton.inCircle(46, 46, 48, 48), "a circle");
        try (Chat chat = new Chat(run(30, null))) {
            LatestButton down = chat.h.down;
            down.layout(0, 0, 48, 48);
            check(!down.onTouchEvent(new MotionEvent(MotionEvent.ACTION_DOWN, 2, 2, 0, 1)), "a corner is the message's");
            check(down.onTouchEvent(new MotionEvent(MotionEvent.ACTION_DOWN, 24, 24, 0, 1)), "the circle is the button's");
            check(down.getLayoutParams().width == 48 && down.getLayoutParams().height == 48, "48 dp");
            android.widget.FrameLayout.LayoutParams corner = (android.widget.FrameLayout.LayoutParams) down.getLayoutParams();
            check(corner.gravity == (android.view.Gravity.BOTTOM | android.view.Gravity.END), "at the end side");
        }
    }

    private static void notificationEndsAtTheNewest() {
        try (Chat chat = window(NativeSendFlow.Kind.PLAIN)) {
            chat.h.view.openAtNewest(THREAD);
            chat.settle();
            check(chat.state().selectedMessageId == null && chat.h.adapter.find("m30") >= 0
                    && chat.h.rows.getFirstVisiblePosition() == chat.h.adapter.getCount() - 1, "from a window");
        }
        try (Chat chat = new Chat(run(30, null))) {
            chat.scrollTo("m3");
            chat.h.view.openAtNewest(THREAD);
            chat.settle();
            check(chat.h.rows.getFirstVisiblePosition() == chat.h.adapter.getCount() - 1, "from further up");
        }
    }

    private static void headerLine() {
        try (Chat chat = new Chat(NativeSendFlow.Kind.ENCRYPTED, page(null, null, run(3, null)))) {
            check("End-to-end encrypted".equals(chat.banner()), "encrypted: " + chat.banner());
        }
        try (Chat chat = new Chat(NativeSendFlow.Kind.PLAIN, page(null, null, run(3, null)))) {
            check("".equals(chat.banner()), "not encrypted: " + chat.banner());
        }
    }
}
