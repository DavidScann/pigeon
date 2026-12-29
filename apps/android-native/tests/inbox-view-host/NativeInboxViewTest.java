package org.messengpui.nativeapp;

import android.content.Context;
import android.text.TextUtils;
import android.view.View;
import android.view.ViewGroup;
import android.view.MotionEvent;
import android.view.inputmethod.EditorInfo;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Objects;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Future;
import java.util.concurrent.Executor;
import java.util.function.Consumer;
import org.messengpui.nativeapp.NativeSendFlow.Kind;
import org.messengpui.nativeapp.NativeInboxCompose.Command;
import org.messengpui.nativeapp.NativeInboxCompose.Pending;
import org.messengpui.nativeapp.NativeInboxCompose.Snapshot;

/** Drive the production view, adapter and controller with separate worker and UI queues. */
public final class NativeInboxViewTest {
    /**
     * A part of the page by its place from the top: the bar, the search box with what is under it, the status, "Retry"
     * and the rows, which are all in the {@link ListStage}, and then what is under them.
     */
    static View part(ViewGroup page, int at) {
        ListStage stage = (ListStage) page.getChildAt(0);
        return at < 4 ? stage.head().getChildAt(at) : at == 4 ? stage.getChildAt(0) : page.getChildAt(at - 4);
    }

    private static final String THREADS = " threads/続き\n ";
    static final String HISTORY = " history:\u0000🧵 ";
    private static final String NEWER = " next reply:\u0000🪁 ";
    private static final String RESULTS = " results:/\u0000🌙\n";
    private static final String QUERY = "  Zoë 🙂  ";
    static final NativeInbox.Message FIRST = new NativeInbox.Message(
            "mid:one", "thread/01", "sender:1", "Zoë 🙂", 11);
    static final NativeInbox.Message SECOND = new NativeInbox.Message(
            "mid:two", " thread:二/02 ", " sender:🙂 ", "  ZOË 🙂\ne\u0301\nthree\nfour  ", 10);
    static final NativeInbox.Message OLDER = new NativeInbox.Message(
            "mid:old", SECOND.threadId, "sender:1", "  earlier text\n", 9);
    private static final NativeInbox.Message OLDEST = new NativeInbox.Message(
            "mid:oldest", SECOND.threadId, "sender:2", "oldest", 1);
    private static final NativeInbox.Message REPLY = new NativeInbox.Message(
            "mid:reply", SECOND.threadId, "one", "I got it", 11);
    private static final NativeInbox.Message HEAD = new NativeInbox.Message(
            "mid:latest", SECOND.threadId, "two", "See you there", 12);
    private static final NativeInbox.Page CENTER = new NativeInbox.Page(
            new NativeInbox.Message[]{SECOND, OLDER}, HISTORY, NEWER, 0);
    private static final NativeInbox.Page ABOVE = new NativeInbox.Page(
            new NativeInbox.Message[]{REPLY}, null, "one more", 0);
    private static int assertions;

    static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    static NativeInbox.Page page(String next, NativeInbox.Message... messages) {
        return new NativeInbox.Page(messages, next, 0);
    }

    static TextView find(View view, String label) {
        if (view.getVisibility() != View.VISIBLE) return null;
        if (view instanceof TextView && label.contentEquals(((TextView) view).getText())) return (TextView) view;
        if (!(view instanceof ViewGroup)) return null;
        ViewGroup group = (ViewGroup) view;
        for (int i = 0; i < group.getChildCount(); i++) {
            TextView found = find(group.getChildAt(i), label);
            if (found != null) return found;
        }
        return null;
    }

    /** The labels of a row of buttons, in order. */
    static String labels(ViewGroup group) {
        StringBuilder text = new StringBuilder();
        for (int i = 0; group != null && i < group.getChildCount(); i++) {
            if (group.getChildAt(i).getVisibility() != View.VISIBLE) continue;
            if (text.length() > 0) text.append(",");
            text.append(((TextView) group.getChildAt(i)).getText());
        }
        return text.toString();
    }

    private static void action(TextView control, boolean available) {
        check(control.getVisibility() == (available ? View.VISIBLE : View.GONE)
                && control.isEnabled() == available, control.getText() + " availability");
    }

    /**
     * A history row ends with the sender's picture, the reactions, the local reaction, "Edited" and the
     * read line. A card sits between the body and these, so they are found from the end.
     */
    private static TextView last(LinearLayout row, int back) { return (TextView) row.getChildAt(row.getChildCount() - back); }
    private static TextView face(LinearLayout row) { return last(row, 6); }
    private static TextView pill(LinearLayout row) { return last(row, 5); }
    private static TextView local(LinearLayout row) { return last(row, 4); }
    private static TextView edited(LinearLayout row) { return last(row, 3); }
    private static TextView seenLine(LinearLayout row) { return last(row, 1); }

    /** Set before building an Inbox to give its reader a way to send; null for a plain read-only source. */
    static NativeSendFlow.Sender senderForNext;
    /** Set before building an Inbox to run it with the signed-in feature hooks and this palette. */
    static NativeInboxView.Features featuresForNext;

    static final class Inbox implements NativeInboxController.Reader, AutoCloseable {
        final LinearLayout composition, options;
        final LinearLayout bar;
        final NativeSendFlow.Sender sender = senderForNext;
        LinearLayout rootView;
        /** The whole screen, which {@link #rootView} is a page of when there are tabs. */
        LinearLayout screenView;
        NativeInboxActivity.Store activity;
        private final DraftStore store;
        final ArrayDeque<Runnable> worker = new ArrayDeque<>();
        final ArrayDeque<Runnable> ui = new ArrayDeque<>();
        final NativeInboxController controller = new NativeInboxController(
                "/fixture/inbox.sqlite", "local-owner", this, worker::add, ui::add, 2, null);
        final NativeInboxView view;
        final TextView back, face, messages, latest, find, submit, title, banner, status, retry, newer, match, more, searchMessages;
        final EditText search;
        final ListView rows;
        final LatestButton down;
        final NativeInboxAdapter adapter;
        final ViewGroup window;
        int exits;
        private NativeInbox.Page reply;
        private String requestedThread, requestedCursor;
        String requestedQuery, requestedMessage;
        int reads;
        private int newerReads, requestedLimit;

        Inbox() { this(null); }

        Inbox(NativeInboxController.SavedState saved) {
            this(saved, null);
        }

        Inbox(NativeInboxController.SavedState saved, DraftStore store) {
            this(saved, store, true);
        }

        Inbox(NativeInboxController.SavedState saved, DraftStore store, boolean firstLayout) {
            this.store = store;
            Context context = new Context();
            LinearLayout root = new LinearLayout(context);
            if (saved == null) controller.start();
            else check(controller.restoreState(saved), "restore before attaching the new view");
            rootView = root;
            // The activity's content frame: the overlay goes beside the screen, over it.
            window = new ViewGroup(context);
            window.addView(root, new ViewGroup.LayoutParams(-1, -1));
            view = featuresForNext == null ? new NativeInboxView(context, root, controller, 1f, this::exit)
                    : new NativeInboxView(context, root, controller, 1f, this::exit, featuresForNext);
            screenView = root;
            // With tabs, the chats are the first page of the screen, over the bar.
            if (featuresForNext != null && featuresForNext.hasSettings() && sender != null)
                rootView = root = (LinearLayout) root.getChildAt(0);
            // Keep knowledge of the view hierarchy here, without adding production test hooks.
            bar = (LinearLayout) part(root, 0);
            LinearLayout header = (LinearLayout) bar.getChildAt(0);
            back = (TextView) header.getChildAt(0);
            face = (TextView) header.getChildAt(1);
            messages = (TextView) header.getChildAt(3);
            latest = (TextView) header.getChildAt(4);
            find = (TextView) header.getChildAt(5);
            LinearLayout titles = (LinearLayout) header.getChildAt(2);
            title = (TextView) titles.getChildAt(0);
            banner = (TextView) (titles.getChildCount() > 2 ? titles.getChildAt(2) : bar.getChildAt(1));
            LinearLayout searching = (LinearLayout) part(root, 1);
            LinearLayout editor = (LinearLayout) searching.getChildAt(0);
            searchMessages = (TextView) searching.getChildAt(1);
            search = (EditText) editor.getChildAt(0);
            submit = (TextView) editor.getChildAt(1);
            status = (TextView) part(root, 2);
            retry = (TextView) part(root, 3);
            // A signed-in chat lays its arrow button over the list; the local inbox has the list alone.
            View area = part(root, 4);
            down = area instanceof FrameLayout ? (LatestButton) ((FrameLayout) area).getChildAt(1) : null;
            rows = (ListView) (down == null ? area : ((FrameLayout) area).getChildAt(0));
            adapter = (NativeInboxAdapter) rows.getAdapter();
            LinearLayout footer = (LinearLayout) part(root, 5);
            more = (TextView) footer.getChildAt(0);
            match = (TextView) footer.getChildAt(1);
            newer = (TextView) footer.getChildAt(2);
            composition = (LinearLayout) part(root, 6);
            options = (LinearLayout) part(root, 7);
            if (firstLayout) drain();
        }

        @Override public NativeInboxCompose.Store compose(String path, String account, String thread,
                Executor executor) {
            if (store == null) return null;
            check("/fixture/inbox.sqlite".equals(path) && "local-owner".equals(account)
                    && SECOND.threadId.equals(thread), "bound to exact conversation");
            return store;
        }

        @Override public NativeInboxActivity.Store activity(String path, String account, Executor ui) {
            return activity;
        }

        @Override public NativeSendFlow.Sender sender() { return sender; }
        @Override public boolean readOnly() { return sender != null; }
        @Override public boolean searchesChats() { return sender != null; }
        NativeInboxController.ThreadList requestedList;
        @Override public Future<NativeInbox.Page> readList(String path, String account,
                NativeInboxController.ThreadList list, String cursor, int limit) {
            requestedList = list;
            return respond(null, cursor);
        }
        @Override public Future<NativeInbox.Page> searchChats(String path, String account, String query, String cursor, int limit) {
            requestedQuery = query;
            return respond(null, cursor);
        }

        /** What a long press opened in a signed-in chat, or null. */
        MessageOverlay overlay() {
            return window.getChildCount() > 1 ? (MessageOverlay) window.getChildAt(1) : null;
        }
        ViewGroup pill() { return (ViewGroup) overlay().getChildAt(2); }
        /** The bar is the last thing in the panel; More opens its sheet above it. */
        ViewGroup bar() {
            ViewGroup panel = (ViewGroup) overlay().getChildAt(3);
            return (ViewGroup) panel.getChildAt(panel.getChildCount() - 1);
        }
        ViewGroup sheet() {
            ViewGroup panel = (ViewGroup) overlay().getChildAt(3);
            return panel.getChildCount() < 2 ? null : (ViewGroup) ((ViewGroup) panel.getChildAt(0)).getChildAt(0);
        }
        /** The first button on the overlay with this label, or null. */
        TextView button(String label) { return overlay() == null ? null : find(overlay(), label); }
        void tap(String label) {
            TextView button = button(label);
            check(button != null, "a button labelled " + label);
            check(button.performClick(), label + " can be pressed");
        }

        TextView reaction(int code) {
            return (TextView) ((LinearLayout) options.getChildAt(1)).getChildAt(code - 1);
        }

        LinearLayout quote() { return (LinearLayout) composition.getChildAt(2); }
        TextView reply() { return (TextView) ((LinearLayout) options.getChildAt(0)).getChildAt(1); }
        EditText input() { return (EditText) ((LinearLayout) composition.getChildAt(3)).getChildAt(0); }
        TextView queue() { return (TextView) ((LinearLayout) composition.getChildAt(3)).getChildAt(1); }
        TextView choice(int i) { return (TextView) ((LinearLayout) composition.getChildAt(1)).getChildAt(i); }
        TextView composeNotice() { return (TextView) composition.getChildAt(0); }
        TextView remove(LinearLayout row) { return (TextView) ((LinearLayout) row.getChildAt(2)).getChildAt(1); }

        void openComposer() {
            complete(null, null, page(null, SECOND, FIRST));
            row(0, null).performClick();
            drain();
            check(composition.getVisibility() == View.GONE, "composer waits for history");
            complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            check(composition.getVisibility() == View.VISIBLE && !input().isEnabled(),
                    "input waits for saved draft");
        }

        @Override public Future<NativeInbox.Page> readThreads(
                String path, String account, String cursor, int limit) {
            return respond(null, cursor);
        }

        @Override public Future<NativeInbox.Page> readHistory(
                String path, String account, String thread, String cursor, int limit) {
            requestedMessage = null;
            requestedLimit = limit;
            return respond(thread, cursor);
        }

        @Override public Future<NativeInbox.Page> readNewerHistory(
                String path, String account, String thread, String cursor, int limit) {
            newerReads++;
            return respond(thread, cursor);
        }

        @Override public Future<NativeInbox.Page> readFromMessage(
                String path, String account, String thread, String messageId, int limit) {
            requestedMessage = messageId;
            return respond(thread, null);
        }

        @Override public Future<NativeInbox.Page> searchMessages(
                String path, String account, String query, String cursor, int limit) {
            requestedQuery = query;
            return respond(null, cursor);
        }

        @Override public Future<NativeInbox.Page> searchThread(String path, String account, String thread,
                String query, String cursor, int limit) {
            requestedQuery = query;
            return respond(thread, cursor);
        }

        private Future<NativeInbox.Page> respond(String thread, String cursor) {
            reads++;
            requestedThread = thread;
            requestedCursor = cursor;
            return CompletableFuture.completedFuture(replies.isEmpty() ? reply : replies.remove());
        }

        final ArrayDeque<NativeInbox.Page> replies = new ArrayDeque<>();

        /** One pending read that takes several pages. */
        void pages(String thread, NativeInbox.Page... each) {
            check(worker.size() == 1, "exactly one pending read");
            replies.addAll(Arrays.asList(each));
            worker.remove().run();
            check(replies.isEmpty() && Objects.equals(thread, requestedThread), "read every page");
            drain();
        }

        void drain() {
            while (!ui.isEmpty()) ui.remove().run();
            rows.layout(0, 0, 360, search.getVisibility() == View.GONE ? 500 : 600);
        }

        void queueResult(String thread, String cursor, NativeInbox.Page result) {
            check(worker.size() == 1, "exactly one pending page read");
            reply = result;
            int previous = reads;
            worker.remove().run();
            check(reads == previous + 1 && Objects.equals(thread, requestedThread)
                    && Objects.equals(cursor, requestedCursor), "read the exact thread and cursor once");
        }

        void complete(String thread, String cursor, NativeInbox.Page result) {
            queueResult(thread, cursor, result);
            drain();
        }

        LinearLayout row(int index, View recycled) {
            return (LinearLayout) adapter.getView(index, recycled, rows);
        }

        void notice(String expected) {
            check(status.getVisibility() == View.VISIBLE && expected.contentEquals(status.getText()),
                    "expected status " + expected);
        }

        void anchor(int position, int offset) {
            check(rows.getFirstVisiblePosition() == position && rows.getChildAt(0) != null
                    && rows.getChildAt(0).getTop() - rows.getListPaddingTop() == offset,
                    "expected row " + position + " at " + offset + ", got " + rows.getFirstVisiblePosition()
                            + " at " + (rows.getChildAt(0) == null ? "none" : rows.getChildAt(0).getTop()
                            - rows.getListPaddingTop()));
        }

        void exit() { exits++; close(); }
        @Override public void close() { view.dispose(); drain(); }
    }

    private static void failuresAndEmptyResults() {
        try (Inbox h = new Inbox()) {
            check(!h.search.isSaveEnabled() && h.search.getImportantForAutofill() == View.IMPORTANT_FOR_AUTOFILL_NO,
                    "the filter stays out of saved UI state and autofill");
            h.notice("Loading messages…");
            action(h.retry, false);
            action(h.more, false);
            h.complete(null, null, NativeInbox.Page.failure(NativeInbox.Error.INVALID_REQUEST));
            h.notice("Couldn’t read your messages.");
            action(h.retry, true);
            h.retry.performClick();
            h.retry.performClick();
            h.drain();
            action(h.retry, false);
            h.complete(null, null, page(null));
            h.notice("No local messages are available.");
            h.search.setText("missing");
            h.complete(null, null, page(null, FIRST));
            h.notice("No matching threads.");
            action(h.more, false);
            h.search.setText("");
            h.complete(null, null, page(null, SECOND));
            h.row(0, null).performClick();
            h.complete(SECOND.threadId, null, NativeInbox.Page.failure(NativeInbox.Error.READ_FAILED));
            h.notice("Couldn’t read your messages.");
            h.retry.performClick();
            h.complete(SECOND.threadId, null, page(null));
            h.notice("No local messages are available.");
            action(h.retry, false);
            h.view.back();
            h.drain();
            check(h.adapter.getItem(0) == SECOND && h.exits == 0, "Back restores the loaded list");
            h.back.performClick();
            check(h.exits == 1 && h.controller.state().closed, "header Back exits to Chats and closes");
        }
    }

    private static void queryAndPagingRaces() {
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(THREADS, FIRST));
            LinearLayout old = h.row(0, null);
            h.more.performClick();
            h.more.performClick();
            h.drain();
            action(h.more, false);
            h.queueResult(null, THREADS, NativeInbox.Page.failure(NativeInbox.Error.BUSY));
            h.search.setText("Zo");
            h.queueResult(null, null, page(null, FIRST));
            h.search.setText(QUERY);
            h.search.setSelection(3);
            old.performClick();
            h.drain();
            check(QUERY.equals(h.controller.state().query) && h.adapter.getCount() == 0,
                    "latest keystroke wins over the queued page, error and old row");
            h.notice("Loading messages…");
            h.complete(null, null, page(THREADS, OLDER));
            h.notice("No matches yet. Load older pages to keep searching.");
            action(h.more, true);
            h.more.performClick();
            h.complete(null, THREADS, page("last", SECOND));
            check(h.adapter.getCount() == 1 && h.adapter.getItem(0) == SECOND,
                    "a later page can contain the first match");
            h.notice("Showing matches from loaded pages. Load older to search more.");
            old.performClick();
            check(h.worker.isEmpty() && h.controller.state().selectedThreadId == null,
                    "replaced rows stay inactive after rendering");
            h.more.performClick();
            h.complete(null, "last", NativeInbox.Page.failure(NativeInbox.Error.READ_FAILED));
            h.notice("Couldn’t read your messages.");
            check(h.adapter.getItem(0) == SECOND, "failed continuation keeps existing hits");
            action(h.more, false);
            action(h.retry, true);
            h.retry.performClick();
            h.complete(null, "last", page(null, FIRST));
            check(h.adapter.getCount() == 2 && h.adapter.getItem(1) == FIRST,
                    "retry appends once and keeps the result order");
            check(h.search.getSelectionStart() == 3 && QUERY.contentEquals(h.search.getText()),
                    "rendering the same query leaves the editor and selection intact");
            check(h.status.getVisibility() == View.GONE, "scope notice ends on the final page");
            action(h.retry, false);
            action(h.more, false);
        }
    }

    private static void backDuringRead() {
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(THREADS, FIRST, SECOND));
            h.rows.setSelectionFromTop(1, -12);
            h.drain();
            h.row(1, null).performClick();
            h.drain();
            h.queueResult(SECOND.threadId, null, page(HISTORY, SECOND));
            h.view.back();
            h.drain();
            check(h.adapter.getCount() == 2 && h.controller.state().history.rows.isEmpty(),
                    "hardware Back rejects an already queued history response");
            h.anchor(1, -12);
            h.row(0, null).performClick();
            h.drain();
            h.queueResult(FIRST.threadId, null, page(null, FIRST));
            h.ui.remove().run(); // The result is committed, but the view callback is still queued.
            check(h.controller.state().history.loaded && h.adapter.getCount() == 0,
                    "history read finished before its render");
            h.back.performClick();
            h.back.performClick(); // The header still belongs to history.
            h.drain();
            check(h.exits == 0 && h.controller.state().screen == NativeInboxController.Screen.THREADS,
                    "one header Back works between delivery and rendering without also exiting");
            h.anchor(1, -12);
        }
    }

    private static void rowsNavigationAndRecreation() {
        NativeInboxController.SavedState saved;
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null));
            h.search.setText(QUERY);
            h.complete(null, null, page(THREADS, FIRST, SECOND));
            LinearLayout row = h.row(0, null);
            TextView identity = (TextView) row.getChildAt(0), body = (TextView) row.getChildAt(1);
            check(h.row(1, row) == row && SECOND.threadId.contentEquals(identity.getText())
                    && SECOND.body.contentEquals(body.getText()), "reuse shows the current opaque ID and text");
            check(row.isFocusable() && h.adapter.isEnabled(1) && body.getMaxLines() == 3
                    && body.getEllipsize() == TextUtils.TruncateAt.END, "thread preview is actionable and bounded");
            check(("Open local conversation " + SECOND.threadId + ". " + SECOND.body)
                    .contentEquals(row.getContentDescription()), "description follows the current thread");
            h.rows.setSelectionFromTop(1, -17);
            h.drain();
            row.performClick();
            h.more.performClick();
            h.drain();
            check(h.title.getVisibility() == View.VISIBLE && SECOND.threadId.contentEquals(h.title.getText())
                    && h.search.getVisibility() == View.GONE, "history shows its exact ID and hides the filter");
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            h.anchor(1, 0);
            LinearLayout message = h.row(0, row);
            identity = (TextView) message.getChildAt(1);
            body = (TextView) message.getChildAt(4);
            check(message != row && OLDER.senderId.contentEquals(identity.getText())
                    && OLDER.body.contentEquals(body.getText()), "history row shows sender and full message");
            check(!message.performClick() && !message.isClickable() && !message.isFocusable()
                    && message.getContentDescription() == null, "history drops the preview action and description");
            check(body.getEllipsize() == null && body.getMaxLines() == Integer.MAX_VALUE
                    && body.isTextSelectable() && h.adapter.isEnabled(1),
                    "history text is selectable, keyboard reachable and untruncated");
            h.more.performClick();
            h.rows.setSelectionFromTop(0, -23);
            h.complete(SECOND.threadId, HISTORY, NativeInbox.Page.failure(NativeInbox.Error.BUSY));
            h.anchor(0, -23);
            action(h.retry, true);
            h.retry.performClick();
            h.queueResult(SECOND.threadId, HISTORY, page(null, OLDEST));
            saved = h.view.saveState();
            h.view.dispose();
            h.drain();
            check(h.adapter.getCount() == 2 && h.controller.state().closed,
                    "retired view ignores a queued completion");
        }
        try (Inbox h = new Inbox(saved)) {
            check(h.worker.isEmpty() && h.adapter.getCount() == 2, "recreation keeps only committed rows");
            h.anchor(0, -23);
            action(h.more, true);
            h.more.performClick();
            h.rows.setSelectionFromTop(0, -9);
            h.rows.layout(0, 0, 360, 500);
            h.complete(SECOND.threadId, HISTORY, page(null, OLDEST));
            check(h.adapter.getCount() == 3, "history continuation prepends after recreation");
            h.anchor(1, -9);
            action(h.more, false);
            LinearLayout history = h.row(0, null);
            h.back.performClick();
            h.drain();
            check(h.search.getVisibility() == View.VISIBLE && QUERY.contentEquals(h.search.getText())
                    && h.search.getSelectionStart() == QUERY.length(), "filter restored without a fresh query");
            h.anchor(1, -17);
            check("Local inbox".contentEquals(h.title.getText()),
                    "Back removes the previous thread ID");
            action(h.more, true);
            LinearLayout thread = h.row(1, history);
            check(thread != history && !((TextView) thread.getChildAt(1)).isTextSelectable()
                    && thread.isClickable() && thread.performClick(),
                    "a history holder cannot leak into a preview row");
            h.drain();
            h.anchor(1, -9);
            check(h.worker.isEmpty() && h.adapter.getCount() == 3, "returning to cached history keeps pages");
            h.view.back();
            h.drain();
            h.more.performClick();
            h.complete(null, THREADS, page(null));
            check(h.search.length() > 0, "the list is still searched");
            h.view.back();
            check(h.search.length() == 0 && h.exits == 0, "Back ends the search and stays");
            h.drain();
            check(h.controller.state().query.isEmpty(), "with the whole list");
            h.complete(null, null, page(null));
            h.view.back();
            h.search.setText("after disposal");
            h.back.performClick();
            h.view.back();
            check(h.exits == 1 && h.worker.isEmpty(), "disposal retires search and both Back controls");
        }
    }

    private static void searchAndOpenExactMessage() {
        NativeInboxController.SavedState saved;
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(THREADS, FIRST, SECOND));
            h.search.setText(QUERY);
            h.complete(null, null, page(THREADS, FIRST, SECOND));
            h.rows.setSelectionFromTop(1, -13);
            h.drain();
            action(h.messages, true);
            check("android.widget.Button".contentEquals(h.messages.getAccessibilityClassName())
                    && "Search all local messages".contentEquals(h.messages.getContentDescription()),
                    "full message search is a named button");
            h.messages.performClick();
            h.drain();
            action(h.messages, false);
            action(h.latest, false);
            check(!h.submit.isEnabled() && h.submit.getVisibility() == View.VISIBLE
                    && h.search.getText().length() == 0 && !h.search.isSaveEnabled()
                    && (h.search.getImeOptions() & EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING) == 0,
                    "a private empty search field keeps the thread filter separate");
            h.notice("Search your messages.");
            h.search.setText("  \u00a0\u2003");
            h.drain();
            h.search.performEditorAction(EditorInfo.IME_ACTION_SEARCH);
            check(!h.submit.isEnabled() && h.worker.isEmpty(), "all-whitespace draft cannot submit");
            h.search.setText("  earlier ");
            h.drain();
            action(h.submit, true);
            check(h.worker.isEmpty(), "typing in Messages does not scan SQLite");
            h.search.setText("  earlier  ");
            check(h.search.performEditorAction(EditorInfo.IME_ACTION_SEARCH), "IME Search is consumed");
            h.drain();
            h.notice("Searching…");
            h.complete(null, null, page(RESULTS, SECOND, OLDER));
            check("  earlier  ".equals(h.requestedQuery), "IME uses the last edit before its render");
            h.notice("2 matches shown · More available");
            action(h.more, true);
            LinearLayout first = h.row(0, null);
            check(first.getContentDescription().toString().contains(SECOND.senderId)
                    && first.getContentDescription().toString().contains(SECOND.threadId),
                    "result speaks the thread and sender");
            h.more.performClick();
            h.more.performClick();
            h.complete(null, RESULTS, NativeInbox.Page.failure(NativeInbox.Error.BUSY));
            h.notice("Couldn’t read your messages.");
            check(h.adapter.getCount() == 2, "continuation error retains the matching rows");
            action(h.retry, true);
            h.retry.performClick();
            h.complete(null, RESULTS, page(null, OLDEST));
            h.notice("3 matching messages");
            action(h.more, false);
            first.performClick();
            check(h.worker.isEmpty(), "pre-append result is retired");
            h.rows.setSelectionFromTop(1, -19);
            h.drain();
            h.row(1, first).performClick();
            h.drain();
            action(h.latest, true);
            check("Back to message results".contentEquals(h.back.getContentDescription()),
                    "history explains its Back destination");
            h.complete(SECOND.threadId, null, NativeInbox.Page.failure(NativeInbox.Error.READ_FAILED));
            check(OLDER.id.equals(h.requestedMessage), "reused result opens its exact message");
            h.retry.performClick();
            h.complete(SECOND.threadId, null, page(HISTORY, OLDER));
            check(OLDER.id.equals(h.requestedMessage), "Retry does not fall back to the latest page");
            LinearLayout match = h.row(0, first);
            TextView identity = (TextView) match.getChildAt(1);
            int marker = match.getBackgroundColor();
            check(("Match · " + OLDER.senderId).contentEquals(identity.getText())
                    && !match.isClickable(), "selected message is marked in its history");
            h.more.performClick();
            h.complete(SECOND.threadId, HISTORY, page(null, OLDEST));
            check(h.requestedMessage == null && h.row(0, match).getBackgroundColor() != marker
                    && OLDEST.senderId.contentEquals(identity.getText()),
                    "later history uses its cursor and clears the recycled marker");
            h.rows.setSelectionFromTop(0, -21);
            h.drain();
            saved = h.view.saveState();
        }
        try (Inbox h = new Inbox(saved)) {
            h.anchor(0, -21);
            action(h.latest, true);
            check(h.worker.isEmpty() && h.adapter.getItem(1) == OLDER, "match retained on recreation");
            h.latest.performClick();
            h.drain();
            action(h.latest, false);
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            h.anchor(1, 0);
            check(h.requestedMessage == null && h.adapter.getItem(1) == SECOND,
                    "Latest shows the head without the match marker");
            h.back.performClick();
            h.drain();
            h.anchor(1, -19);
            check("  earlier  ".contentEquals(h.search.getText()) && h.adapter.getCount() == 3,
                    "results and raw query reappear after Latest");
            h.row(0, null).performClick();
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            check(SECOND.id.equals(h.requestedMessage), "another hit in this thread opens its own message");
            h.view.back();
            h.drain();
            h.view.back();
            h.drain();
            h.anchor(1, -13);
            check(QUERY.contentEquals(h.search.getText()) && h.adapter.getCount() == 2
                    && h.worker.isEmpty() && h.exits == 0, "Back restores filtered threads without reloading");
            action(h.more, true);
        }
    }

    private static void staleSearchAndInvalidText() {
        NativeInboxController.SavedState saved;
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null, FIRST));
            h.messages.performClick();
            h.drain();
            h.search.setText("old");
            h.drain();
            h.submit.performClick();
            h.queueResult(null, null, page(RESULTS, OLDER));
            h.search.setText("new");
            h.drain();
            check(h.adapter.getCount() == 0 && h.worker.isEmpty(), "editing retires a pending result");
            h.submit.performClick();
            h.complete(null, null, NativeInbox.Page.failure(NativeInbox.Error.INVALID_REQUEST));
            h.notice("Try a shorter search or change the text.");
            action(h.retry, false);
            h.search.setText("missing");
            h.drain();
            h.submit.performClick();
            h.complete(null, null, page(null));
            h.notice("No matching messages.");
            h.search.setText("draft");
            saved = h.view.saveState();
        }
        try (Inbox h = new Inbox(saved)) {
            check("draft".contentEquals(h.search.getText()) && h.worker.isEmpty(),
                    "restore a draft without submission");
            h.submit.performClick();
            h.complete(null, null, page(null, OLDER));
            h.notice("1 matching message");
            LinearLayout result = h.row(0, null);
            h.search.setText("next");
            result.performClick();
            h.drain();
            result.performClick();
            check(h.worker.isEmpty() && h.adapter.getCount() == 0, "retired match cannot open");
            h.submit.performClick();
            h.queueResult(null, null, page(null, FIRST));
            h.view.back();
            h.drain();
            check(h.controller.state().results.rows.isEmpty() && h.adapter.getItem(0) == FIRST,
                    "Back rejects a queued search response");
            h.view.dispose();
            h.messages.performClick();
            h.search.setText("ignored");
            h.search.performEditorAction(EditorInfo.IME_ACTION_SEARCH);
            check(h.worker.isEmpty() && h.exits == 0, "no new work after disposal");
        }
    }

    private static void recreateBeforeIdenticalSearchRenders() {
        NativeInboxController.SavedState saved;
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null, FIRST));
            h.messages.performClick();
            h.drain();
            h.search.setText("coffee");
            h.drain();
            h.submit.performClick();
            h.complete(null, null, page(RESULTS, FIRST, SECOND));
            h.rows.setSelectionFromTop(1, -23);
            h.drain();
            h.submit.performClick();
            saved = h.view.saveState(); // The old list is still on screen.
            check(h.controller.state().results.firstVisible == 0,
                    "an identical submission cannot inherit the old page's viewport");
        }
        try (Inbox h = new Inbox(saved)) {
            h.complete(null, null, page(null, FIRST));
            h.anchor(0, 0);
            h.rows.setSelectionFromTop(0, -5);
            h.drain();
            h.view.saveState();
            check(h.controller.state().results.topOffsetPx == -5,
                    "a shorter first page still accepts later viewport saves");
        }
    }

    private static void openWithContext(Inbox h) {
        h.complete(null, null, page(THREADS, FIRST, SECOND));
        h.rows.setSelectionFromTop(1, -11);
        h.drain();
        action(h.newer, false);
        action(h.match, false);
        h.messages.performClick();
        h.drain();
        h.search.setText(QUERY);
        h.drain();
        h.submit.performClick();
        h.complete(null, null, page(RESULTS, FIRST, SECOND));
        action(h.newer, false);
        action(h.match, false);
        h.rows.setSelectionFromTop(1, -16);
        h.drain();
        h.row(1, null).performClick();
        h.drain();
        action(h.newer, false);
        action(h.match, false);
        h.complete(SECOND.threadId, null, CENTER);
        h.anchor(1, 0);
        action(h.more, true);
        action(h.newer, true);
        action(h.match, true);
        check("Load newer".contentEquals(h.newer.getText())
                && "Return to match".contentEquals(h.match.getText())
                && "android.widget.Button".contentEquals(h.newer.getAccessibilityClassName())
                && "android.widget.Button".contentEquals(h.match.getAccessibilityClassName()),
                "newer history and match return expose named buttons");
    }

    private static void newerHistoryAndReturnToMatch() {
        NativeInboxController.SavedState saved;
        try (Inbox h = new Inbox()) {
            openWithContext(h);
            h.newer.performClick();
            h.newer.performClick();
            h.more.performClick();
            h.drain();
            action(h.newer, false);
            action(h.more, false);
            h.rows.setSelectionFromTop(0, -8);
            h.drain();
            h.complete(SECOND.threadId, NEWER, NativeInbox.Page.failure(NativeInbox.Error.BUSY));
            h.anchor(0, -8);
            action(h.retry, true);
            action(h.newer, false);
            action(h.more, false);
            h.retry.performClick();
            h.drain();
            h.rows.setSelectionFromTop(0, -26); // Scroll while the newer read is in progress.
            h.complete(SECOND.threadId, NEWER, ABOVE);
            h.anchor(0, -26);
            check(h.newerReads == 2 && h.adapter.getItem(2) == REPLY && h.adapter.getItem(1) == SECOND
                    && h.adapter.getItem(0) == OLDER, "retry appends once in the requested direction");
            check(h.banner.getText().toString().contains("1 newer message loaded below"),
                    "the offline banner explains where to find newly loaded replies");
            action(h.more, true);
            action(h.newer, true);
            h.more.performClick();
            h.complete(SECOND.threadId, HISTORY, page(null, OLDEST));
            h.anchor(1, -26);
            action(h.more, false);
            h.newer.performClick();
            h.complete(SECOND.threadId, "one more", page(null, HEAD));
            h.anchor(1, -26);
            check(h.adapter.getCount() == 5 && h.adapter.getItem(4) == HEAD
                    && h.adapter.getItem(0) == OLDEST && h.newerReads == 3, "both ends exhausted");
            check(h.banner.getText().toString().contains("2 newer messages loaded below"),
                    "additional pages count all messages below the match");
            action(h.newer, false);
            action(h.more, false);
            action(h.match, true);
            LinearLayout row = h.row(2, null);
            int marker = row.getBackgroundColor();
            check(("Match · " + SECOND.senderId).contentEquals(((TextView) row.getChildAt(1)).getText())
                    && h.row(0, row).getBackgroundColor() != marker
                    && h.row(2, row).getBackgroundColor() == marker, "marker follows the exact shifted message");
            h.match.performClick();
            h.drain();
            h.anchor(2, 0);
            h.rows.setSelectionFromTop(0, -9);
            h.drain();
            h.match.performClick(); // Even if the last controller anchor was already the match.
            saved = h.view.saveState();
            check(h.worker.isEmpty(), "return to match uses the displayed list only");
        }
        try (Inbox h = new Inbox(saved)) {
            h.anchor(2, 0);
            h.rows.setSelectionFromTop(0, -7);
            h.drain();
            h.back.performClick();
            h.match.performClick();
            h.drain();
            h.anchor(1, -16);
            check("Offline · No Messenger connection".contentEquals(h.banner.getText()),
                    "leaving the match clears its context count");
            action(h.match, false);
            h.row(1, null).performClick();
            h.drain();
            h.anchor(2, 0);
            check(h.worker.isEmpty() && h.adapter.getCount() == 5, "reopen the cached result at the match");
            h.latest.performClick();
            h.match.performClick();
            h.complete(SECOND.threadId, null, page(HISTORY, HEAD, REPLY));
            h.anchor(1, 0);
            action(h.match, false);
            action(h.newer, false);
            h.view.back();
            h.drain();
            h.anchor(1, -16);
            h.view.back();
            h.drain();
            h.anchor(1, -11);
        }
    }

    private static void recreateDuringNewerRead() {
        for (int callbacks = 0; callbacks <= 2; callbacks++) {
            NativeInboxController.SavedState saved;
            try (Inbox h = new Inbox()) {
                openWithContext(h);
                h.newer.performClick();
                h.drain();
                h.rows.setSelectionFromTop(0, -31);
                h.queueResult(SECOND.threadId, NEWER, ABOVE);
                // Save before commit, between commit and render, and before the next layout.
                for (int i = 0; i < callbacks; i++) h.ui.remove().run();
                saved = h.view.saveState();
            }
            try (Inbox h = new Inbox(saved)) {
                h.anchor(0, -31);
                check(h.worker.isEmpty() && h.adapter.getItem(0) == OLDER,
                        "rotation preserves the actual visible row and its offset");
                h.newer.performClick();
                if (callbacks == 0) h.complete(SECOND.threadId, NEWER, ABOVE);
                else h.complete(SECOND.threadId, "one more", page(null, HEAD));
                h.anchor(0, -31);
                h.match.performClick();
                h.drain();
                h.anchor(1, 0);
            }
        }
    }

    private static void showMatchBelowAnchor(Inbox h, int top) {
        View hit = new View(new Context());
        hit.setMeasuredHeightForTest(80);
        hit.setTop(top);
        h.rows.showNextRowForTest(hit);
    }

    private static void rotationKeepsVisibleMatch(boolean visible) {
        NativeInboxController.SavedState saved;
        try (Inbox h = new Inbox()) {
            openWithContext(h);
            h.rows.setSelectionFromTop(0, -17);
            if (visible) showMatchBelowAnchor(h, 410);
            h.drain();
            h.anchor(0, -17);
            saved = h.view.saveState();
        }
        try (Inbox h = new Inbox(saved, null, false)) {
            // A second rotation before the first layout must retain the intent.
            saved = h.view.saveState();
        }
        try (Inbox h = new Inbox(saved, null, false)) {
            showMatchBelowAnchor(h, 380);
            h.drain();
            h.anchor(0, -17);
        }
        try (Inbox h = new Inbox(saved, null, false)) {
            // A partially clipped match should only move a reader who saw it.
            showMatchBelowAnchor(h, 445);
            h.drain();
            if (visible) h.anchor(1, 0);
            else h.anchor(0, -17);
            h.rows.setSelectionFromTop(0, -12);
            h.drain();
            h.anchor(0, -12);
        }
        try (Inbox h = new Inbox(saved)) {
            // Only the first row now fits. Restore the match if it was visible.
            if (visible) h.anchor(1, 0);
            else h.anchor(0, -17);
        }
    }

    private static void recreateDuringOlderRead() {
        for (int callbacks = 0; callbacks <= 2; callbacks++) {
            NativeInboxController.SavedState saved;
            try (Inbox h = new Inbox()) {
                openWithContext(h);
                h.more.performClick();
                h.drain();
                h.rows.setSelectionFromTop(0, -7);
                h.queueResult(SECOND.threadId, HISTORY, page(null, OLDEST));
                for (int i = 0; i < callbacks; i++) h.ui.remove().run();
                saved = h.view.saveState();
            }
            try (Inbox h = new Inbox(saved)) {
                int index = callbacks == 0 ? 0 : 1;
                h.anchor(index, -7);
                check(h.adapter.getItem(index) == OLDER, "same exact received row survives prepend");
                if (callbacks == 0) {
                    h.more.performClick();
                    h.complete(SECOND.threadId, HISTORY, page(null, OLDEST));
                }
                h.anchor(1, -7);
                h.match.performClick();
                h.drain();
                h.anchor(2, 0);
            }
        }
    }

    static void insert() {
        NativeInbox.Changes.publish("/fixture/inbox.sqlite", "local-owner");
    }

    private static void updatesAtHead() {
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null));
            insert();
            insert();
            h.drain();
            check(h.controller.state().loading && h.adapter.getCount() == 0,
                    "an empty inbox starts refreshing automatically");
            h.complete(null, null, page(THREADS, SECOND, FIRST));
            h.anchor(0, 0);
            action(h.retry, false);
            h.row(0, null).performClick();
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            insert();
            h.drain();
            check(h.adapter.getItem(1) == SECOND, "keep old history visible while refreshing");
            h.queueResult(SECOND.threadId, null, page("fresh", REPLY, SECOND));
            check(h.ui.size() == 1, "one conditional completion is pending");
            h.ui.remove().run();
            check(h.ui.isEmpty() && h.adapter.getItem(1) == REPLY,
                    "viewport check and automatic row replacement occupy the same UI callback");
            // A scroll can still arrive before the first layout using the replacement rows.
            h.rows.setSelectionFromTop(0, -11);
            h.drain();
            h.anchor(0, -11);
            h.rows.setSelectionFromTop(1, 0);
            h.drain();
            check(h.adapter.getItem(1) == REPLY && h.adapter.getCount() == 2,
                    "incoming message replaces first page in place");
            h.anchor(1, 0);
            insert();
            h.drain();
            h.queueResult(SECOND.threadId, null, page("latest", HEAD, REPLY));
            h.rows.setSelectionFromTop(0, -29);
            h.drain();
            check(h.adapter.getItem(1) == REPLY && h.controller.state().updatesAvailable
                    && h.worker.isEmpty(), "scroll during automatic refresh keeps old history");
            h.anchor(0, -29);
            action(h.retry, true);
            check("Inbox updated · Refresh".contentEquals(h.retry.getText()), "refresh has a named action");
            h.more.performClick();
            h.complete(SECOND.threadId, "fresh", page(null, OLDER));
            h.anchor(1, -29);
            check(h.adapter.getItem(0) == OLDER && h.worker.isEmpty(),
                    "paging can continue on the old snapshot");
            h.rows.setSelectionFromTop(2, 0);
            h.drain();
            insert();
            h.drain();
            check(h.worker.isEmpty() && h.adapter.getCount() == 3,
                    "a second insert cannot discard an already loaded page");
            h.retry.performClick();
            h.retry.performClick();
            h.complete(SECOND.threadId, null, NativeInbox.Page.failure(NativeInbox.Error.BUSY));
            check(h.adapter.getCount() == 3 && "Retry".contentEquals(h.retry.getText()),
                    "refresh error keeps rows without a retry loop");
            h.retry.performClick();
            h.complete(SECOND.threadId, null, page("latest", HEAD, REPLY));
            h.anchor(1, 0);
            check(h.adapter.getItem(1) == HEAD && h.adapter.getCount() == 2,
                    "retry installs the replacement and retires old pages");
            h.back.performClick();
            h.drain();
            check(h.adapter.getItem(0) == SECOND && h.worker.size() == 1,
                    "returning to a stale thread head triggers its own refresh");
            h.complete(null, null, page(null, HEAD, FIRST));
            check(h.adapter.getItem(0) == HEAD && !h.controller.state().updatesAvailable,
                    "thread preview catches up after leaving history");
        }
    }

    private static void rebindDuringEdit() {
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null, SECOND));
            h.search.setText("previous");
            h.complete(null, null, page(null, FIRST));
            h.controller.setBinding("/fixture/inbox.sqlite", "another-owner");
            h.search.setText("previous!");
            h.messages.performClick();
            check(h.controller.state().query.isEmpty() && h.worker.size() == 1,
                    "a stale filter and search action cannot enter the new binding");
            h.drain();
            check(h.search.getText().length() == 0 && h.adapter.getCount() == 0,
                    "rebind clears the editor and rows before results arrive");
            h.complete(null, null, page(null, FIRST));
            h.search.setText("Zo");
            h.search.setText("Zoë");
            check("Zoë".equals(h.controller.state().query), "same-binding rapid edits still apply");
        }
    }

    private static void hiddenFilterDuringRefresh() {
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null, SECOND));
            h.row(0, null).performClick();
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            insert();
            h.drain();
            h.queueResult(SECOND.threadId, null, page("latest", REPLY, SECOND));
            h.controller.setQuery("hidden filter");
            check(h.worker.isEmpty(), "hidden thread filter preserves the guarded history refresh");
            h.rows.setSelectionFromTop(0, -29);
            h.drain();
            check(h.adapter.getItem(0) == OLDER && h.controller.state().updatesAvailable,
                    "hidden filter cannot remove the scroll guard");
            h.anchor(0, -29);
            h.back.performClick();
            h.complete(null, null, page(null, SECOND));
            check(h.adapter.getCount() == 0, "the new thread filter applies upon return");
        }
    }

    private static void updatesWhileReading() {
        NativeInboxController.SavedState saved;
        try (Inbox h = new Inbox()) {
            openWithContext(h);
            h.newer.performClick();
            h.complete(SECOND.threadId, NEWER, ABOVE);
            h.rows.setSelectionFromTop(0, -14);
            h.drain();
            saved = h.view.saveState();
        }
        insert();
        try (Inbox h = new Inbox(saved)) {
            h.anchor(0, -14);
            check(h.worker.isEmpty() && h.adapter.getItem(0) == OLDER,
                    "an update during rotation preserves reading position");
            action(h.retry, true);
            action(h.newer, true);
            h.retry.performClick();
            h.complete(SECOND.threadId, null, CENTER);
            check(SECOND.id.equals(h.requestedMessage) && h.adapter.getItem(1) == SECOND,
                    "refresh reopens the same match at the current generation");
            h.anchor(1, 0);
            action(h.retry, false);
            h.back.performClick();
            h.drain();
            h.anchor(1, -16);
            action(h.retry, true);
            check(h.worker.isEmpty() && h.controller.state().updatesAvailable,
                    "cached search does not scan again until requested");
            h.retry.performClick();
            h.complete(null, null, page(null, FIRST));
            check(QUERY.equals(h.requestedQuery) && h.adapter.getCount() == 1,
                    "refresh reruns exactly the submitted search");
            h.anchor(0, 0);
            h.back.performClick();
            h.drain();
            h.anchor(1, -11);
            check(h.worker.isEmpty(), "scrolled thread list waits for explicit refresh");
            action(h.retry, true);
            h.retry.performClick();
            h.complete(null, null, page(null, HEAD, FIRST));
            h.anchor(0, 0);
            h.rows.setSelectionFromTop(0, -7);
            insert();
            h.drain();
            h.anchor(0, -7);
            check(h.worker.isEmpty(), "partial first row counts as reading");
            h.retry.performClick();
            h.queueResult(null, null, page(null, HEAD));
            h.view.dispose();
            h.drain();
            check(h.adapter.getCount() == 2, "closing the view suppresses refresh completion");
        }
    }

    private static final class DraftStore implements NativeInboxCompose.Store {
        Command command;
        Consumer<Snapshot> callback;

        @Override public void apply(Command next, Consumer<Snapshot> completion) {
            check(command == null, "one composer operation at a time");
            command = next;
            callback = completion;
        }

        void finish(int operation, Snapshot result) {
            check(command != null && command.operation == operation, "command " + operation);
            Consumer<Snapshot> completion = callback;
            command = null;
            callback = null;
            completion.accept(result);
        }

        void ok(int op, long revision, String draft, Pending... items) {
            finish(op, new Snapshot(revision, draft, items, 0));
        }

        Pending item() {
            check(command.operation == Command.QUEUE, "queue issued");
            return new Pending(command.clientId, command.text, command.timestampMs);
        }
    }

    private static void replyFromContext(boolean scoped, boolean rotate) {
        DraftStore store = new DraftStore();
        Inbox h = new Inbox(null, store);
        try {
            if (scoped) {
                h.openComposer();
                store.ok(Command.LOAD, 1, "earlier");
                h.rows.setSelectionFromTop(0, -18);
                h.drain();
                h.find.performClick();
                h.drain();
                h.search.setText(QUERY);
                h.drain();
                h.submit.performClick();
                h.complete(SECOND.threadId, null, page(null, SECOND));
                h.row(0, null).performClick();
                h.complete(SECOND.threadId, null, CENTER);
            } else openWithContext(h);
            h.row(1, null).getChildAt(4).performClick();
            TextView stale = h.reply();
            check("Reply".contentEquals(stale.getText()) && store.command == null,
                    "viewing a search action does not change the draft");
            h.view.back();
            stale.performClick();
            check(h.worker.isEmpty() && store.command == null, "dismissed reply action does nothing");
            h.row(0, null).getChildAt(4).performClick();
            TextView open = h.reply();
            open.performClick();
            open.performClick();
            h.drain();
            check(h.controller.state().selectedMessageId == null && store.command == null,
                    "wait for latest history before binding the draft");
            h.complete(SECOND.threadId, null, page(HISTORY, HEAD, REPLY));
            if (rotate) {
                NativeInboxController.SavedState saved = h.view.saveState();
                h.close();
                h = new Inbox(saved, store);
                store.finish(Command.LOAD, NativeInboxCompose.FAILED);
                check(!h.input().isEnabled() && store.command == null, "read failure cannot overwrite a draft");
                h.choice(0).performClick();
            }
            Pending item = new Pending("before", "keep me", 3);
            store.finish(Command.LOAD, new Snapshot(4, "existing", NativeInboxCompose.Reply.from(SECOND),
                    new Pending[]{item}, 0));
            h.drain();
            check(h.input().hasFocus() && "existing".contentEquals(h.input().getText())
                    && h.adapter.getItem(2) == item && h.input().getSelectionEnd() == 8,
                    "preserve the loaded queue and draft on reply");
            check(store.command.operation == Command.SAVE && store.command.revision == 4
                    && store.command.text.equals("existing") && store.command.replyId.equals(OLDER.id),
                    "exact context row outside latest page replaces only the quote");
            NativeInboxCompose.Reply target = NativeInboxCompose.Reply.from(OLDER);
            store.finish(Command.SAVE, new Snapshot(5, "existing", target, new Pending[]{item}, 0));
            check(store.command == null && ((TextView) h.quote().getChildAt(0)).getText().toString()
                    .endsWith(OLDER.body), "after save target remains selected exactly once");
            h.back.performClick();
            h.drain();
            check(QUERY.contentEquals(h.search.getText()) && store.command == null, "search preserved");
            if (!scoped) h.anchor(1, -16);
            else {
                h.back.performClick();
                h.drain();
                store.finish(Command.LOAD, new Snapshot(5, "existing", target, new Pending[]{item}, 0));
                h.drain();
                h.anchor(0, -18);
                check(h.adapter.getItem(0) == OLDER && store.command == null, "original history reopens once");
            }
        } finally { h.close(); }
    }

    private static void leaveBeforeReplyLoads() {
        for (boolean latest : new boolean[]{false, true}) {
            DraftStore store = new DraftStore();
            try (Inbox h = new Inbox(null, store)) {
                openWithContext(h);
                h.row(0, null).getChildAt(4).performClick();
                h.reply().performClick();
                h.drain();
                if (latest) h.complete(SECOND.threadId, null, page(null, HEAD));
                else h.queueResult(SECOND.threadId, null, page(null, HEAD));
                h.view.back();
                if (latest) store.ok(Command.LOAD, 2, "original");
                h.drain();
                check(h.controller.state().screen == NativeInboxController.Screen.SEARCH && store.command == null,
                        "Back during loading cancels reply without touching saved data");
            }
        }
    }

    private static void followQuotedSource() {
        DraftStore store = new DraftStore();
        NativeInboxCompose.Reply recent = NativeInboxCompose.Reply.from(OLDER);
        NativeInboxCompose.Reply earlier = NativeInboxCompose.Reply.from(OLDEST);
        Pending answer = new Pending("queued", "answer", 1, earlier);
        Pending next = new Pending("plain", "after", 2);
        NativeInboxController.SavedState saved;
        try (Inbox h = new Inbox(null, store)) {
            h.openComposer();
            store.finish(Command.LOAD, new Snapshot(3, "draft", recent, new Pending[]{answer, next}, 0));
            h.drain();
            h.rows.setSelectionFromTop(2, -11);
            h.input().setText("draft edited");
            h.input().setSelection(3, 1);
            View detail = h.quote().getChildAt(0);
            check(detail.isFocusable() && detail.isClickable() && detail.getContentDescription().toString()
                    .contains(OLDER.body), "draft source is an accessible action");
            detail.performClick();
            h.drain();
            check(h.worker.isEmpty() && h.controller.state().viewingReply && "‹ Chat".contentEquals(h.back.getText())
                    && "Show original".contentEquals(h.match.getText()) && h.adapter.getCount() == 2,
                    "cached source requires no read or pending output");
            action(h.find, false);
            action(h.latest, false);
            h.anchor(0, 0);
            check(((TextView) h.row(0, null).getChildAt(1)).getText().toString().equals("Original · " + OLDER.senderId),
                    "original carries the exact sender");
            check(store.command.text.equals("draft edited") && store.command.replyId.equals(OLDER.id)
                    && h.composition.getVisibility() == View.GONE, "draft flushed when opening source");
            store.finish(Command.SAVE, new Snapshot(4, "draft edited", recent, new Pending[]{answer, next}, 0));
            h.view.back();
            h.drain();
            h.anchor(2, -11);
            check(h.input().getText().toString().equals("draft edited") && h.input().getSelectionStart() == 3
                    && h.input().getSelectionEnd() == 1 && store.command == null, "exact editor restored");
            detail.performClick();
            check(!h.controller.state().viewingReply, "old header is retired");
            LinearLayout row = h.row(2, null);
            View source = row.getChildAt(0);
            check(source.isClickable() && source.isFocusable() && source.getContentDescription().toString()
                    .contains(OLDEST.body), "unsent source is an accessible action");
            h.row(3, row);
            check(!source.isClickable() && !source.isFocusable() && source.getContentDescription() == null
                    && !source.performClick(), "plain row cannot open a stale source");
            h.row(2, row);
            h.remove(row).performClick();
            source.performClick();
            check(!h.controller.state().viewingReply, "removal confirmation blocks jumping");
            h.view.back();
            source.performClick();
            source.performClick();
            h.drain();
            h.complete(SECOND.threadId, null, NativeInbox.Page.failure(NativeInbox.Error.BUSY));
            check(OLDEST.id.equals(h.requestedMessage) && h.retry.isEnabled(), "uncached source supports retry");
            h.retry.performClick();
            h.complete(SECOND.threadId, null, new NativeInbox.Page(new NativeInbox.Message[]{OLDEST}, null, NEWER, 0));
            check(OLDEST.id.equals(h.requestedMessage) && h.adapter.getItem(0) == OLDEST, "retry opens exact source");
            h.newer.performClick();
            h.complete(SECOND.threadId, NEWER, page(null, SECOND, OLDER));
            check(h.adapter.getCount() == 3 && h.banner.getText().toString().contains("below the original"),
                    "read newer context from original");
            h.rows.setSelectionFromTop(2, -9);
            h.match.performClick();
            h.drain();
            h.anchor(0, 0);
            saved = h.view.saveState();
        }
        try (Inbox h = new Inbox(saved, store)) {
            check(h.controller.state().viewingReply && h.adapter.getItem(0) == OLDEST,
                    "recreation keeps original destination");
            h.back.performClick();
            h.drain();
            h.anchor(2, -11);
            check(h.adapter.getItem(2) == answer && h.input().getSelectionEnd() == 1 && store.command == null,
                    "Back from restored source retains queued anchor, draft and selection");
            h.back.performClick();
            h.drain();
            check(h.controller.state().screen == NativeInboxController.Screen.THREADS,
                    "source destination consumed exactly once");
        }
    }

    private static void replyAndRecreate() {
        DraftStore store = new DraftStore();
        NativeInboxController.SavedState saved;
        View retiredClear;
        NativeInboxCompose.Reply source = NativeInboxCompose.Reply.from(OLDER);
        try (Inbox h = new Inbox(null, store)) {
            h.openComposer();
            h.row(0, null).getChildAt(4).performClick();
            check("Cancel".contentEquals(h.reply().getText()), "no reply until draft is loaded");
            h.view.back();
            store.ok(Command.LOAD, 0, "typed first");
            h.input().setSelection(6, 1);
            h.row(0, null).getChildAt(4).performClick();
            TextView stale = h.reply();
            check("Reply".contentEquals(stale.getText()), "received bubble offers reply");
            h.view.back();
            h.row(1, null).getChildAt(4).performClick();
            stale.performClick();
            check(store.command == null && h.options.getVisibility() == View.VISIBLE,
                    "retired Reply cannot choose a second target");
            h.reply().performClick();
            check(h.input().hasFocus() && h.quote().getVisibility() == View.VISIBLE
                    && h.options.getVisibility() == View.GONE && h.input().getSelectionStart() == 6
                    && h.input().getSelectionEnd() == 1, "reply keeps selected draft text");
            check(store.command.replyId.equals(SECOND.id) && store.command.text.equals("typed first"),
                    "save the exact target with existing text");
            retiredClear = h.quote().getChildAt(1);
            h.row(0, null).getChildAt(4).performClick();
            h.reply().performClick();
            retiredClear.performClick();
            check(((TextView) h.quote().getChildAt(0)).getText().toString().contains(OLDER.body),
                    "stale cancellation cannot clear a replacement");
            store.finish(Command.SAVE, new Snapshot(1, "typed first", NativeInboxCompose.Reply.from(SECOND),
                    new Pending[0], 0));
            check(OLDER.id.equals(store.command.replyId), "replacement serialized");
            retiredClear = h.quote().getChildAt(1);
            saved = h.view.saveState();
        }
        try (Inbox h = new Inbox(saved, store)) {
            store.finish(Command.SAVE, new Snapshot(2, "typed first", source, new Pending[0], 0));
            retiredClear.performClick();
            check(h.quote().getVisibility() == View.VISIBLE && store.command == null,
                    "restored quote ignores prior view");
            h.quote().getChildAt(1).performClick();
            check(h.quote().getVisibility() == View.GONE && store.command.replyId == null
                    && store.command.text.equals("typed first"), "cancel keeps draft");
            store.ok(Command.SAVE, 3, "typed first");
            h.row(0, null).getChildAt(4).performClick();
            h.reply().performClick();
            h.queue().performClick();
            store.finish(Command.SAVE, new Snapshot(4, "typed first", source, new Pending[0], 0));
            check(OLDER.id.equals(store.command.replyId), "queued reply uses original exact ID");
            Pending reply = new Pending(store.command.clientId, store.command.text, store.command.timestampMs, source);
            Pending plain = new Pending("plain", "after", 7);
            store.ok(Command.QUEUE, 5, "", reply, plain);
            h.drain();
            check(h.quote().getVisibility() == View.GONE && h.input().getText().length() == 0,
                    "successful queue consumes quote and text");
            LinearLayout row = h.row(2, null);
            TextView caption = (TextView) row.getChildAt(0);
            check(caption.getVisibility() == View.VISIBLE && caption.getText().toString().contains(OLDER.body)
                    && caption.getText().toString().contains(OLDER.senderId), "reply source excerpt and sender");
            check(h.row(3, row) == row && caption.getVisibility() == View.GONE && caption.getText().length() == 0,
                    "recycled unquoted bubble forgets the old target");
        }
    }

    private static void composeAndRecreate() {
        DraftStore store = new DraftStore();
        NativeInboxController.SavedState saved;
        EditText retired;
        TextView oldQueue;
        Pending first;
        try (Inbox h = new Inbox(null, store)) {
            h.openComposer();
            store.ok(Command.LOAD, 0, "");
            retired = h.input();
            oldQueue = h.queue();
            check(retired.isEnabled() && !retired.isSaveEnabled() && !retired.isSingleLine()
                    && retired.getImportantForAutofill() == View.IMPORTANT_FOR_AUTOFILL_NO
                    && (retired.getImeOptions() & EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING) == 0,
                    "private multiline local draft");
            check(!oldQueue.isEnabled(), "no empty message");
            retired.setText("  ");
            check(!oldQueue.isEnabled(), "no blank message");
            for (int i = 0; i < 100; i++) retired.setText("hello " + i);
            check(store.command == null && retired.runDelayed() && !retired.runDelayed(), "coalesced save");
            check(store.command.text.equals("hello 99"), "last edit persisted");
            retired.setText("from the emulator 🧺");
            oldQueue.performClick();
            check(!oldQueue.isEnabled(), "suppress duplicates while saving");
            oldQueue.performClick();
            retired.setText("next draft");
            retired.setSelection(7, 2);
            h.rows.setSelectionFromTop(0, -9);
            store.ok(Command.SAVE, 1, "hello 99");
            first = store.item();
            check(first.body.equals("from the emulator 🧺") && store.command.revision == 1,
                    "queue original text after intermediate save");
            saved = h.view.saveState();
        }
        check(!retired.runDelayed() && !retired.isEnabled() && !oldQueue.isEnabled(), "retired controls");
        try (Inbox h = new Inbox(saved, store)) {
            check(h.input() != retired && "next draft".contentEquals(h.input().getText())
                    && h.input().getSelectionStart() == 7 && h.input().getSelectionEnd() == 2,
                    "preserve selection and new draft while queueing");
            retired.setText("retired");
            oldQueue.performClick();
            store.ok(Command.QUEUE, 2, "", first);
            check(store.command.text.equals("next draft"), "selection and text stay with new editor");
            store.ok(Command.SAVE, 3, "next draft", first);
            h.drain();
            h.anchor(0, -9);
            check(h.adapter.getCount() == 3 && h.adapter.getItem(2) == first && h.adapter.getItem(0) == OLDER,
                    "pending suffix preserves received history");
            LinearLayout row = h.row(2, null);
            check(((TextView) row.getChildAt(1)).getText().toString().equals(first.body)
                    && ((TextView) ((LinearLayout) row.getChildAt(2)).getChildAt(0)).getText()
                    .toString().contains("Unsent"), "local bubble with explicit status");
            h.more.performClick();
            h.complete(SECOND.threadId, HISTORY, page(null, OLDEST));
            h.anchor(1, -9);
            h.remove(row).performClick();
            check(h.choice(0).getVisibility() == View.GONE, "detached row cannot remove");
            h.remove(h.row(3, row)).performClick();
            check(h.choice(0).getText().toString().equals("Remove now") && !h.queue().isEnabled(),
                    "removal requires confirmation");
            h.view.back();
            check(store.command == null && h.controller.state().screen == NativeInboxController.Screen.HISTORY,
                    "Back dismisses confirmation");
            // The first pending item is taller than the screen. A second reply must
            // not displace the reader while part of the first bubble is still below.
            h.rows.getChildAt(0).setMeasuredHeightForTest(900);
            h.rows.setSelectionFromTop(3, -12);
            h.queue().performClick();
            Pending second = store.item();
            store.ok(Command.QUEUE, 4, "", first, second);
            h.drain();
            h.anchor(3, -12);
            check(h.adapter.getItem(4) == second && h.input().getText().length() == 0,
                    "pending newest last and successful queue clears editor");
            saved = h.view.saveState();
        }
        try (Inbox h = new Inbox(saved, store)) {
            h.anchor(3, -12);
            h.remove(h.row(4, null)).performClick();
            h.choice(0).performClick();
            check(store.command.clientId.equals(((Pending) h.adapter.getItem(4)).clientId), "exact removal");
            h.rows.getChildAt(0).setMeasuredHeightForTest(900);
            store.ok(Command.REMOVE, 5, "", first);
            h.drain();
            h.anchor(3, -12);
            h.input().setText("back draft");
            h.back.performClick();
            check(!h.input().isEnabled() && !h.input().runDelayed() && store.command.text.equals("back draft"),
                    "Back drains the last edit");
            store.ok(Command.SAVE, 6, "back draft", first);
            h.drain();
            NativeInbox.Message head = (NativeInbox.Message) h.adapter.getItem(0);
            check(h.composition.getVisibility() == View.GONE && h.composition.getChildCount() == 0
                    && h.adapter.getCount() == 2 && head.id.equals(SECOND.id) && head.body.equals(SECOND.body),
                    "Back after commit keeps received head");
            check(h.worker.isEmpty() && h.row(0, null).getContentDescription().toString()
                    .endsWith("Draft · 1 unsent · back draft"), "update preview in place on Back");
            h.row(0, null).performClick();
            h.drain();
            store.ok(Command.LOAD, 6, "back draft", first);
            h.drain();
            h.anchor(3, -12);
            check(h.input().getText().toString().equals("back draft"), "reopen restores durable draft");
        }
    }

    private static void saveDuringRemoval(boolean fail) {
        DraftStore store = new DraftStore();
        try (Inbox h = new Inbox(null, store)) {
            h.openComposer();
            Pending old = new Pending("one", "earlier", 1);
            store.ok(Command.LOAD, 1, "", old);
            h.drain();
            h.input().setText("unsaved edit");
            h.remove(h.row(2, null)).performClick();
            TextView confirm = h.choice(0), cancel = h.choice(1);
            check("Remove now".contentEquals(confirm.getText()) && "Cancel".contentEquals(cancel.getText()),
                    "confirm before debounce");
            check(h.input().runDelayed(), "save starts while the prompt is open");
            if (fail) {
                store.finish(Command.SAVE, NativeInboxCompose.BUSY);
                check(h.composeNotice().getText().toString().contains("save")
                        && "Retry".contentEquals(h.choice(0).getText()), "save failure replaces prompt");
                confirm.performClick();
                cancel.performClick();
                check(store.command == null && "unsaved edit".contentEquals(h.input().getText()),
                        "stale confirmation cannot retry or discard the draft");
                h.choice(0).performClick();
                store.ok(Command.SAVE, 2, "unsaved edit", old);
            } else {
                store.ok(Command.SAVE, 2, "unsaved edit", new Pending("one", "earlier", 1));
                check(h.adapter.getItem(2) == old && "Remove now".contentEquals(h.choice(0).getText()),
                        "saving a draft leaves pending rows and confirmation in place");
                h.choice(0).performClick();
                check(store.command.operation == Command.REMOVE && store.command.revision == 2
                        && store.command.clientId.equals("one"), "confirmed item uses updated revision");
                store.ok(Command.REMOVE, 3, "unsaved edit");
            }
        }
    }

    private static void reopenPosition(int row, int offset, boolean rotate, boolean scroll) {
        DraftStore store = new DraftStore();
        Pending first = new Pending("one", "earlier", 1), last = new Pending("two", "latest", 2);
        Inbox h = new Inbox(null, store);
        try {
            h.openComposer();
            store.ok(Command.LOAD, 2, "", first, last);
            h.drain();
            h.rows.setSelectionFromTop(row, offset);
            h.drain();
            h.anchor(row, offset);
            h.view.back();
            h.drain();
            h.row(0, null).performClick();
            h.drain();
            check(store.command.operation == Command.LOAD && h.adapter.getCount() == 2,
                    "cached history appears while unsent items reload");
            if (scroll) h.rows.setSelectionFromTop(0, -27);
            if (rotate) {
                NativeInboxController.SavedState state = h.view.saveState();
                h.close();
                h = new Inbox(state, store);
            }
            store.ok(Command.LOAD, 2, "", first, last);
            h.drain();
            h.anchor(scroll ? 0 : row, scroll ? -27 : offset);
        } finally {
            h.close();
        }
    }

    private static void delayedRetry(boolean beforeCheck) {
        DraftStore store = new DraftStore();
        try (Inbox h = new Inbox(null, store)) {
            h.openComposer();
            store.ok(Command.LOAD, 1, "saved");
            h.input().setText("mine");
            check(h.input().runDelayed(), "save draft before refusal");
            Snapshot conflict = new Snapshot(0, "", new Pending[0], 3);
            if (beforeCheck) store.finish(Command.SAVE, conflict);
            store.finish(beforeCheck ? Command.LOAD : Command.SAVE, NativeInboxCompose.BUSY);
            TextView retry = h.choice(0), revert = h.choice(1);
            check((beforeCheck ? "Check again" : "Retry").contentEquals(retry.getText()), "retry action");
            retry.performClick();
            if (!beforeCheck) store.finish(Command.SAVE, conflict);
            store.ok(Command.LOAD, 2, "theirs");
            check("Keep mine".contentEquals(h.choice(0).getText()), "show draft choice");
            retry.performClick();
            revert.performClick();
            check(store.command == null && "mine".contentEquals(h.input().getText()),
                    "no old action can decide a new conflict");
            h.choice(0).performClick();
            check(store.command.revision == 2 && store.command.text.equals("mine"), "explicit choice");
            store.ok(Command.SAVE, 3, "mine");
        }
    }

    private static void localPreviews() {
        StringBuilder characters = new StringBuilder();
        for (int i = 0; i < 160; i++) characters.append("🧵");
        Pending a = new Pending("one", "first", 20), b = new Pending("two", "second", 10);
        NativeInbox.Preview draft = new Snapshot(1, characters + "tail", new Pending[]{a}, 0).preview();
        check(draft.excerpt.equals(characters + "…"), "cap after 160 complete scalars");
        NativeInbox.Preview exact = new Snapshot(1, characters.toString(), new Pending[0], 0).preview();
        check(exact.excerpt.equals(characters.toString()), "no ellipsis at exact limit");
        NativeInbox.Preview[] local = {draft,
            new Snapshot(2, "", new Pending[]{a, b}, 0).preview(),
            new Snapshot(3, "", new Pending[]{a}, 0).preview(),
            new Snapshot(4, "  ", new Pending[0], 0).preview(),
            new Snapshot(5, "", new Pending[0], 0).preview(), null};
        String[] text = {"Draft · 1 unsent · " + characters + "…", "2 unsent · second",
                "Unsent · first", "Draft", SECOND.body, SECOND.body};
        try (Inbox h = new Inbox()) {
            LinearLayout row = null;
            for (int i = 0; i < local.length; i++) {
                NativeInbox.Message message = new NativeInbox.Message(SECOND.id, SECOND.threadId,
                        SECOND.senderId, SECOND.body, SECOND.timestampMs, local[i]);
                h.adapter.submit(NativeInboxController.Screen.THREADS, java.util.Collections.singletonList(message),
                        null, java.util.Collections.emptyList());
                row = h.row(0, row);
                TextView body = (TextView) row.getChildAt(1);
                check(text[i].contentEquals(body.getText()) && row.getContentDescription().toString()
                        .equals("Open local conversation " + SECOND.threadId + ". " + text[i]),
                        "screen and accessibility use the same current preview");
                int tint = body.getCurrentTextColor();
                h.adapter.submit(NativeInboxController.Screen.SEARCH, java.util.Collections.singletonList(message),
                        null, java.util.Collections.emptyList());
                check(h.row(0, row) == row && SECOND.body.contentEquals(body.getText())
                        && row.getContentDescription().toString().endsWith(SECOND.body),
                        "recycled result row never shows a draft");
                check((i < 4) != (tint == body.getCurrentTextColor()), "clear the local preview color");
            }
        }
    }

    private static final class Choices implements NativeInboxActivity.Store {
        NativeInbox.Message row;
        int code;
        Consumer<NativeInboxActivity.Result> callback;
        @Override public void apply(NativeInbox.Message row, int code,
                Consumer<NativeInboxActivity.Result> callback) {
            check(this.callback == null, "at most one local write");
            this.row = row;
            this.code = code;
            this.callback = callback;
        }
        void finish(int status, NativeInbox.Activity state) {
            Consumer<NativeInboxActivity.Result> reply = callback;
            callback = null;
            reply.accept(new NativeInboxActivity.Result(status, state));
        }
    }

    private static void receivedChoices() {
        Choices choices = new Choices();
        DraftStore store = new DraftStore();
        try (Inbox h = new Inbox(null, store)) {
            h.activity = choices;
            h.openComposer();
            store.ok(Command.LOAD, 1, "untouched");
            h.rows.onWindowFocusChanged(false);
            h.rows.runPosted();
            check(choices.callback == null, "background window cannot mark read");
            h.rows.setSelectionFromTop(0, 0);
            h.rows.onWindowFocusChanged(true);
            h.rows.runPosted();
            check(choices.callback == null, "offscreen head remains unmarked");
            h.rows.setSelectionFromTop(1, 0);
            h.rows.getChildAt(0).setMeasuredHeightForTest(800);
            h.drain();
            h.rows.runPosted();
            check(choices.callback == null, "partial long message remains unmarked");
            h.rows.setSelectionFromTop(1, -308);
            h.drain();
            h.rows.runPosted();
            check(choices.row == SECOND && choices.code == NativeInboxActivity.MARK_READ,
                    "end of newest received message marks only that head");
            choices.finish(NativeInboxActivity.OK, new NativeInbox.Activity(0, 0, 1, NativeInbox.Activity.READ));
            h.drain();
            h.rows.runPosted();
            check(choices.callback == null, "a read acknowledgement cannot trigger itself");
            TextView first = (TextView) h.row(0, null).getChildAt(4);
            first.setHasSelectionForTest(true);
            first.performClick();
            check(h.options.getVisibility() == View.GONE, "text selection takes priority");
            first.setHasSelectionForTest(false);
            first.clearFocus();
            first.onTouchEvent(new android.view.MotionEvent(android.view.MotionEvent.ACTION_DOWN));
            first.onTouchEvent(new android.view.MotionEvent(android.view.MotionEvent.ACTION_CANCEL));
            check(!first.hasFocus() && h.options.getVisibility() == View.GONE,
                    "cancelled touch cannot focus or open actions");
            first.onTouchEvent(new android.view.MotionEvent(android.view.MotionEvent.ACTION_DOWN));
            first.onTouchEvent(new android.view.MotionEvent(android.view.MotionEvent.ACTION_UP));
            check(h.options.getVisibility() == View.VISIBLE, "first tap on a selectable bubble opens the picker");
            TextView staleLike = h.reaction(2);
            check(h.options.getVisibility() == View.VISIBLE && h.composition.getVisibility() == View.GONE,
                    "picker replaces input without losing draft");
            for (int i = 1; i <= 6; i++) check(h.reaction(i).getContentDescription().toString()
                    .startsWith("React with "), "six named reactions");
            h.view.back();
            check(h.options.getVisibility() == View.GONE && h.composition.getVisibility() == View.VISIBLE
                    && "untouched".contentEquals(h.input().getText()), "Back cancels picker only");
            h.row(1, null).getChildAt(4).performClick();
            staleLike.performClick();
            check(choices.callback == null, "retired palette cannot act on a new target");
            TextView clicked = h.reaction(2);
            clicked.performClick();
            clicked.performClick();
            check(choices.row.id.equals(SECOND.id) && choices.code == 2, "tap chooses exact message");
            choices.finish(NativeInboxActivity.OK, new NativeInbox.Activity(1, 2, 0, 0));
            h.drain();
            LinearLayout row = h.row(1, null);
            TextView badge = local(row);
            check("👍".contentEquals(badge.getText()) && badge.isClickable()
                    && badge.getContentDescription().toString().contains("Like"), "local badge");
            badge.performClick();
            check("Remove Like".contentEquals(h.reaction(2).getContentDescription()), "active choice removes");
            h.reaction(2).performClick();
            check(choices.code == 0 && choices.row.activity.reactionRevision == 1, "explicit clear");
            choices.finish(NativeInboxActivity.CONFLICT, new NativeInbox.Activity(2, 1, 0, 0));
            h.drain();
            check(h.status.getText().toString().contains("changed elsewhere")
                    && "❤️".contentEquals(local(h.row(1, row)).getText()),
                    "conflict displays newer reaction");
            check(h.row(0, row) == row && badge.getVisibility() == View.GONE && !badge.isClickable()
                    && badge.getContentDescription() == null, "recycling clears old reaction");
            h.view.back();
            h.drain();
            check(h.status.getVisibility() == View.GONE, "dismiss old route error");
            LinearLayout thread = h.row(0, null);
            thread.performLongClick();
            TextView mark = (TextView) h.options.getChildAt(1);
            check("Mark as unread".contentEquals(mark.getText()), "current head is read");
            mark.performClick();
            check(choices.code == NativeInboxActivity.MARK_UNREAD && choices.row.activity.readRevision == 1,
                    "explicit unread choice uses the last known marker");
            choices.finish(NativeInboxActivity.OK, new NativeInbox.Activity(1, 2, 2, NativeInbox.Activity.UNREAD));
            h.drain();
            thread = h.row(0, thread);
            check(thread.getContentDescription().toString().contains("Unread. Draft · untouched")
                    && ((TextView) thread.getChildAt(0)).getText().toString().startsWith("●"),
                    "unread flag coexists with the latest committed draft");
            thread.performLongClick();
            mark = (TextView) h.options.getChildAt(1);
            check("Mark as read".contentEquals(mark.getText()), "inverse choice");
            mark.performClick();
            choices.finish(NativeInboxActivity.BUSY, null);
            h.drain();
            check(h.status.getText().toString().contains("Try again")
                    && h.row(0, thread).getContentDescription().toString().contains("Unread."),
                    "refusal leaves committed row");
            check(!h.row(1, thread).getContentDescription().toString().contains("Unread."),
                    "recycled thread clears unread label");
        }
    }

    private static void activityScope() {
        Choices choices = new Choices();
        try (Inbox h = new Inbox()) {
            h.activity = choices;
            openWithContext(h);
            h.rows.runPosted();
            check(choices.callback == null, "exact result never marks conversation read");
            h.row(1, null).getChildAt(4).performClick();
            TextView stale = h.reaction(1);
            h.more.performClick();
            h.complete(SECOND.threadId, HISTORY, page(null, OLDEST));
            stale.performClick();
            check(h.options.getVisibility() == View.GONE && choices.callback == null, "paging retires picker");
            h.row(2, null).getChildAt(4).performClick();
            h.reaction(6).performClick();
            choices.finish(NativeInboxActivity.OK, new NativeInbox.Activity(1, 6, 0, 0));
            h.drain();
            h.view.back();
            h.drain();
            check(!h.row(1, null).performLongClick() && h.controller.state().results.rows.get(1).activity.reaction == 6,
                    "search snapshot keeps the exact choice without list actions");
        }
    }

    private static void headingTimes() {
        java.time.ZoneId zone = java.time.ZoneId.systemDefault();
        java.time.LocalDateTime now = java.time.LocalDateTime.of(2026, 12, 25, 12, 0);
        long today = now.atZone(zone).toInstant().toEpochMilli();
        java.util.function.ToLongFunction<java.time.LocalDateTime> at = t -> t.atZone(zone).toInstant().toEpochMilli();
        NativeInboxAdapter adapter = new NativeInboxAdapter(new Context(), 1f, m -> { }, p -> { }, m -> { }, r -> { });
        java.util.Locale before = java.util.Locale.getDefault();
        java.util.Locale.setDefault(java.util.Locale.US);
        try {
            check("10:19".equals(adapter.headingTime(at.applyAsLong(now.withHour(10).withMinute(19)), today)), "today: the time");
            check("Thu 10:00".equals(adapter.headingTime(at.applyAsLong(now.minusDays(1).withHour(10)), today)), "this week: the day");
            check("Dec 5 12:00".equals(adapter.headingTime(at.applyAsLong(now.minusDays(20)), today)), "this year: the date");
            check("Dec 25, 2025 12:00".equals(adapter.headingTime(at.applyAsLong(now.minusYears(1)), today)), "else the year");
            check(!adapter.headingTime(0, today).isEmpty(), "a time of zero still has a heading");
        } finally {
            java.util.Locale.setDefault(before);
        }
    }

    private static void groupedMessages() {
        NativeInbox.Message[] messages = new NativeInbox.Message[5];
        long[] times = {0, 299999, 599999, 1199999, 1200000};
        for (int i = 0; i < times.length; i++) {
            messages[4 - i] = new NativeInbox.Message("i" + i, "friends", i == 4 ? "Jade" : "Arun",
                    "message " + i, times[i]);
        }
        try (Inbox h = new Inbox()) {
            h.adapter.submit(NativeInboxController.Screen.HISTORY, Arrays.asList(messages),
                    null, java.util.Collections.emptyList());
            LinearLayout row = null;
            for (int i : new int[]{0, 1, 2, 3, 4, 1}) {
                LinearLayout bound = h.row(i, row);
                check(row == null || row == bound, "history reuses bubble holder");
                row = bound;
                TextView date = (TextView) row.getChildAt(0), sender = (TextView) row.getChildAt(1);
                TextView body = (TextView) row.getChildAt(4);
                boolean stamp = i == 0 || i == 3;
                check((date.getVisibility() == View.VISIBLE) == stamp && (date.getText().length() > 0) == stamp,
                        "timestamp on first row and after 10 minutes");
                check((sender.getVisibility() == View.VISIBLE) == (i != 1)
                        && (i == 1 ? "" : i == 4 ? "Jade" : "Arun").contentEquals(sender.getText()),
                        "new sender or five minute gap starts a group");
                check(("message " + i).contentEquals(body.getText()) && body.getBackground() != null
                        && body.isTextSelectable() && (i == 1 ? "Arun. message 1".contentEquals(body.getContentDescription())
                        : body.getContentDescription() == null), "recycling keeps selected text and sender context");
            }
            h.adapter.submit(NativeInboxController.Screen.HISTORY, Arrays.asList(messages),
                    "i1", java.util.Collections.emptyList());
            check("Match · Arun".contentEquals(((TextView) h.row(1, row).getChildAt(1)).getText()),
                    "exact hit within a group still identifies the sender");
            NativeInbox.Message direct = new NativeInbox.Message("other", "Mai", "Mai", "hi", 0);
            h.adapter.submit(NativeInboxController.Screen.HISTORY, java.util.Collections.singletonList(direct),
                    null, java.util.Collections.emptyList());
            check(h.row(0, row).getChildAt(1).getVisibility() == View.GONE
                    && "Mai. hi".contentEquals(row.getChildAt(4).getContentDescription()),
                    "a sender matching the title is still identified to accessibility");
        }
    }

    private static NativeInbox.Message detailed(String id, String body, int kind, boolean edited, boolean unsent, String reactions) {
        return new NativeInbox.Message(id, "friends", "Arun", body, 0, null, null, null, false, -1, null, false,
                kind, edited, unsent, reactions);
    }

    private static void editedUnsentAttachmentsAndReactions() {
        NativeInbox.Message[] messages = {
            detailed("p", "plain", NativeInbox.KIND_TEXT, false, false, null),
            detailed("e", "fixed", NativeInbox.KIND_TEXT, true, false, null),
            detailed("u", "", NativeInbox.KIND_TEXT, true, true, "👍 1"),
            detailed("c", "a caption", NativeInbox.KIND_IMAGE, false, false, "❤️ 2  😂 1"),
            detailed("v", "", NativeInbox.KIND_VOICE, false, false, ""),
        };
        try (Inbox h = new Inbox()) {
            h.adapter.submit(NativeInboxController.Screen.HISTORY, Arrays.asList(messages), null,
                    java.util.Collections.emptyList());
            LinearLayout row = null;
            // History lists the last message first, so position n shows messages[4 - n].
            String[] shown = {"🎤 Voice message", "📷 Photo\na caption", "Message unsent", "fixed", "plain"};
            boolean[] edited = {false, false, false, true, false};
            String[] reactions = {null, "❤️ 2  😂 1", null, null, null};
            for (int position = 0; position < 5; position++) {
                row = h.row(position, row);
                TextView body = (TextView) row.getChildAt(4), label = edited(row), summary = pill(row);
                check(shown[position].contentEquals(body.getText()), "position " + position + " shows " + shown[position]);
                check((label.getVisibility() == View.VISIBLE) == edited[position]
                        && (!edited[position] || "Edited".contentEquals(label.getText())), "edited label " + position);
                check((summary.getVisibility() == View.VISIBLE) == (reactions[position] != null)
                        && (reactions[position] == null || reactions[position].contentEquals(summary.getText())),
                        "reactions " + position);
            }
            // An unsent message that was edited and reacted to first shows only the notice.
            row = h.row(2, row);
            check("Message unsent".contentEquals(((TextView) row.getChildAt(4)).getText())
                    && edited(row).getVisibility() == View.GONE && pill(row).getVisibility() == View.GONE,
                    "an unsent message shows only the notice");
            // Recycling a reacted row for a plain message clears everything.
            row = h.row(1, row);
            check(pill(row).getVisibility() == View.VISIBLE, "reactions shown");
            row = h.row(4, row);
            check(pill(row).getVisibility() == View.GONE && edited(row).getVisibility() == View.GONE
                    && "plain".contentEquals(((TextView) row.getChildAt(4)).getText()), "a recycled row keeps nothing");
        }
    }

    private static void chronologicalViewport() {
        DraftStore store = new DraftStore();
        try (Inbox h = new Inbox(null, store)) {
            check(!h.rows.isStackFromBottom(), "thread heads start at the top");
            h.openComposer();
            check(h.rows.isStackFromBottom() && h.adapter.getItem(0) == OLDER
                    && h.adapter.getItem(1) == SECOND, "older first and latest by the composer");
            h.anchor(1, 0);
            store.ok(Command.LOAD, 1, "ready", new Pending("old", "saved", 15));
            h.drain();
            h.anchor(2, 0);
            h.queue().performClick();
            Pending latest = store.item();
            store.ok(Command.QUEUE, 2, "", new Pending("old", "saved", 15), latest);
            h.rows.getChildAt(0).setMeasuredHeightForTest(900);
            h.drain();
            check(h.adapter.getItem(3) == latest, "latest local reply follows the older items");
            h.anchor(3, 500 - 8 - 900);
            h.rows.layout(0, 0, 360, 280);
            h.anchor(3, 280 - 8 - 900);
            h.rows.setSelectionFromTop(3, -50);
            h.rows.layout(0, 0, 360, 280);
            h.rows.layout(0, 0, 360, 500);
            h.anchor(3, -50);
            h.rows.setSelectionFromTop(1, -8);
            h.drain();
            h.more.performClick();
            h.complete(SECOND.threadId, HISTORY, page(null, OLDEST));
            h.anchor(2, -8);
            check(h.adapter.getItem(2) == SECOND && h.adapter.getItem(4) == latest,
                    "older page shifts the same received row and retains pending suffix");
            h.view.back();
            h.drain();
            check(!h.rows.isStackFromBottom(), "thread list restores downward paging");
        }
    }

    /** A picture that loads after its row is placed must not leave the newest message cut off. */
    private static void rowGrowsAtTheEnd() {
        try (Inbox h = new Inbox(null, new DraftStore())) {
            h.openComposer();
            h.drain();
            int last = h.adapter.getCount() - 1;
            h.rows.getChildAt(0).setMeasuredHeightForTest(100);
            h.rows.setSelectionFromTop(last, 392);
            h.rows.layout(0, 0, 360, 500);
            h.anchor(last, 392);
            h.rows.growAtLayoutForTest(900);
            h.rows.layout(0, 0, 360, 500);
            h.anchor(last, 492 - 900);
            // Reading further up: the row on screen stays where it is.
            h.rows.setSelectionFromTop(0, -30);
            h.rows.layout(0, 0, 360, 500);
            h.rows.growAtLayoutForTest(950);
            h.rows.layout(0, 0, 360, 500);
            h.anchor(0, -30);
        }
    }

    private static void findWithDraft(boolean rotate) {
        DraftStore store = new DraftStore();
        Inbox h = new Inbox(null, store);
        try {
            action(h.find, false);
            h.openComposer();
            store.ok(Command.LOAD, 1, "saved");
            h.drain();
            action(h.find, true);
            h.rows.setSelectionFromTop(0, -21);
            h.drain();
            h.input().setText("next draft");
            h.find.performClick();
            h.find.performClick();
            check(!h.input().isEnabled() && !h.input().runDelayed() && store.command.operation == Command.SAVE
                    && store.command.text.equals("next draft"), "Find flushes exactly one draft");
            if (rotate) {
                NativeInboxController.SavedState state = h.view.saveState();
                h.close();
                h = new Inbox(state, store);
            }
            store.ok(Command.SAVE, 2, "next draft");
            h.drain();
            action(h.find, false);
            check(SECOND.threadId.equals(h.controller.state().searchThreadId)
                    && SECOND.threadId.contentEquals(h.title.getText())
                    && "Find in conversation".contentEquals(h.search.getHint())
                    && "Back to conversation".contentEquals(h.back.getContentDescription())
                    && h.worker.isEmpty() && h.composition.getChildCount() == 0,
                    "after save, search only the conversation");
            h.notice("Search this conversation.");
            h.search.setText(QUERY);
            h.drain();
            h.search.performEditorAction(EditorInfo.IME_ACTION_SEARCH);
            h.complete(SECOND.threadId, null, page(RESULTS, SECOND));
            h.more.performClick();
            h.complete(SECOND.threadId, RESULTS, page(null, OLDER));
            h.notice("2 matching messages");
            check(QUERY.equals(h.requestedQuery), "raw thread search query survives paging");
            h.rows.setSelectionFromTop(1, -6);
            h.drain();
            h.row(1, null).performClick();
            h.complete(SECOND.threadId, null, page(null, OLDER));
            check(OLDER.id.equals(h.requestedMessage) && h.composition.getChildCount() == 0,
                    "drill into the exact match without an editor");
            action(h.find, false);
            if (rotate) {
                NativeInboxController.SavedState state = h.view.saveState();
                h.close();
                h = new Inbox(state, store);
            }
            h.back.performClick();
            h.drain();
            h.anchor(1, -6);
            check(QUERY.contentEquals(h.search.getText()), "thread results keep their query");
            h.back.performClick();
            h.drain();
            store.ok(Command.LOAD, 2, "next draft");
            h.drain();
            h.anchor(0, -21);
            check("next draft".contentEquals(h.input().getText()) && h.adapter.getItem(0) == OLDER
                    && h.worker.isEmpty() && h.controller.state().searchThreadId == null,
                    "chat restores original page, offset and saved text without a new history read");
            h.view.back();
            h.drain();
            check(h.controller.state().screen == NativeInboxController.Screen.THREADS,
                    "leaving original chat still returns to threads");
        } finally { h.close(); }
    }

    private static void findFailureAndBack() {
        DraftStore store = new DraftStore();
        try (Inbox h = new Inbox(null, store)) {
            h.openComposer();
            store.ok(Command.LOAD, 1, "prior");
            h.input().setText("unsaved");
            h.find.performClick();
            store.finish(Command.SAVE, NativeInboxCompose.BUSY);
            h.drain();
            check(h.input().isEnabled() && "unsaved".contentEquals(h.input().getText())
                    && h.composeNotice().getText().toString().contains("save"), "failed save cancels Find");
            h.choice(0).performClick();
            store.ok(Command.SAVE, 2, "unsaved");
            h.drain();
            check(h.controller.state().screen == NativeInboxController.Screen.HISTORY,
                    "a retry does not resurrect Find");
            h.input().setText("another edit");
            h.find.performClick();
            h.view.back();
            h.find.performClick();
            store.ok(Command.SAVE, 3, "another edit");
            h.drain();
            check(h.controller.state().screen == NativeInboxController.Screen.THREADS
                    && h.controller.state().searchThreadId == null, "Back wins over Find during a save");
        }
    }

    private static void composeFailures() {
        DraftStore store = new DraftStore();
        try (Inbox h = new Inbox(null, store)) {
            h.openComposer();
            store.finish(Command.LOAD, NativeInboxCompose.FAILED);
            check(!h.input().isEnabled() && h.choice(0).isEnabled(), "load failure allows retry");
            h.choice(0).performClick();
            store.ok(Command.LOAD, 1, "saved");
            h.input().setText("unsaved");
            h.view.back();
            store.finish(Command.SAVE, NativeInboxCompose.FAILED);
            store.ok(Command.LOAD, 1, "saved");
            check(h.input().isEnabled() && h.input().getText().toString().equals("unsaved")
                    && h.composeNotice().getText().toString().contains("save"), "failed Back preserves edit");
            h.choice(0).performClick();
            store.finish(Command.SAVE, new Snapshot(0, "", new Pending[0], 3));
            store.ok(Command.LOAD, 2, "from elsewhere");
            check(h.choice(0).getText().toString().equals("Keep mine") && !h.queue().isEnabled(),
                    "stale save offers choice");
            h.choice(1).performClick();
            check(h.input().getText().toString().equals("from elsewhere") && store.command == null,
                    "choosing saved version does no work");
            h.input().setText("\ud800");
            h.view.back();
            check(!h.queue().isEnabled() && !h.input().runDelayed() && h.choice(1).isEnabled(),
                    "cannot queue malformed text");
            h.choice(1).performClick();
            EditText retired = h.input();
            h.controller.setBinding("different", "owner");
            retired.setText("stale input");
            h.queue().performClick();
            h.drain();
            check(h.composition.getVisibility() == View.GONE && store.command == null
                    && !retired.runDelayed(), "a retired editor cannot act on a different binding");
        }
    }

    /** A scripted session for the send bar: counts every request and answers only when told to. */
    static final class ScriptedSender implements NativeSendFlow.Sender {
        long next = 1, connection = 1, revision;
        final NativeSendFlow.Tracking tracking = new NativeSendFlow.Tracking();
        @Override public NativeSendFlow.Tracking tracking() { return tracking; }
        boolean online = true;
        @Override public boolean online(Kind kind) { return online; }
        final java.util.Map<String,Long> routeChanges = new java.util.HashMap<>();
        @Override public long routeRevision(String thread) { return routeChanges.getOrDefault(thread, revision); }
        @Override public long connection() { return connection; }
        final java.util.List<String> sent = new java.util.ArrayList<>();
        final java.util.List<Consumer<Kind>> checks = new java.util.ArrayList<>();
        final java.util.Map<Long, NativeSendFlow.Outcome> outcomes = new java.util.HashMap<>();

        boolean off;
        @Override public boolean allowed() { return !off; }
        @Override public void checkThread(String id, Consumer<Kind> done) { checks.add(done); }
        @Override public long send(String thread, Kind kind, String text) { sent.add(thread + "|" + text); return next++; }
        @Override public long reply(String thread, Kind kind, String id, String text) {
            sent.add(thread + "|reply|" + kind + "|" + id + "|" + text);
            return next++;
        }
        @Override public long mention(String thread, Kind kind, String id, String text, String[] ids, int[] spans) {
            sent.add(thread + "|mention|" + id + "|" + text + "|" + java.util.Arrays.toString(ids) + java.util.Arrays.toString(spans));
            return next++;
        }
        @Override public long react(String thread, Kind kind, String messageId, String emoji) { sent.add(thread + "|react|" + messageId + "|" + emoji); return next++; }
        @Override public long edit(String thread, Kind kind, String messageId, String newText) { sent.add(thread + "|edit|" + messageId + "|" + newText); return next++; }
        @Override public long unsend(String thread, Kind kind, String messageId) { sent.add(thread + "|unsend|" + messageId); return next++; }
        @Override public long bump(String thread, String messageId) { sent.add(thread + "|bump|" + messageId); return next++; }
        @Override public NativeSendFlow.Outcome outcome(long request) { return outcomes.get(request); }
        /** Which saved message each request is. */
        final java.util.Map<Long, String> savedAs = new java.util.HashMap<>();
        @Override public String savedAs(long session, long request) { return savedAs.get(request); }
        @Override public boolean live() { return true; }
    }

    private static void sendBarInEncryptedChat() {
        ScriptedSender session = new ScriptedSender();
        senderForNext = session;
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            check(h.rootView.getChildCount() == 5, "a send bar sits between the composer and the options");
            LinearLayout bar = (LinearLayout) part(h.rootView, 7);
            TextView line = (TextView) ((LinearLayout) bar.getChildAt(0)).getChildAt(0);
            LinearLayout entry = (LinearLayout) bar.getChildAt(1);
            EditText input = (EditText) entry.getChildAt(0);
            TextView send = (TextView) entry.getChildAt(1);
            check(bar.getVisibility() == View.GONE, "no bar on the thread list");
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            check(session.checks.size() == 0 || bar.getVisibility() == View.GONE, "no bar before history");
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            check(session.checks.size() == 1 && bar.getVisibility() == View.GONE, "the thread is checked before the bar shows");
            session.checks.remove(0).accept(Kind.ENCRYPTED);
            check(bar.getVisibility() == View.VISIBLE && h.banner.getText().toString().equals(NativeSendBar.ENCRYPTED_NOTICE),
                    "bar shown and the read-only note replaced");
            check(send.isEnabled() && line.getVisibility() == View.GONE, "ready, nothing to say yet");
            // An empty box turns the button into a like (implementation choice); typing turns it back into Send.
            check(send.getText().toString().equals(NativeSendBar.LIKE) && session.sent.isEmpty(), "an empty box offers a like and sends nothing by itself");
            input.setText("hello");
            check(send.getText().toString().equals("Send"), "typing turns the like back into Send");
            check(send.performClick(), "pressed");
            check(session.sent.size() == 1 && session.sent.get(0).equals(SECOND.threadId + "|hello"), "one request for that thread");
            check(input.getText().length() == 0 && input.isEnabled() && line.getVisibility() == View.GONE,
                    "box emptied and free, nothing written that would move the list");
            int waiting = h.adapter.getCount() - 1;
            check(h.adapter.getItemViewType(waiting) == 4 && h.adapter.waiting().get(0).words.equals("hello"),
                    "the text waits as the last message");
            input.setText("typed while waiting");
            check(send.isEnabled(), "the next can go before the first is answered");
            h.view.refreshSend();
            check(session.sent.size() == 1, "no news, nothing sent");
            session.outcomes.put(1L, new NativeSendFlow.Outcome("unconfirmed", "timed_out", 0));
            h.view.refreshSend();
            check(line.getText().toString().equals("Not confirmed — check your phone") && send.isEnabled(), "unknown outcome shown");
            check(h.adapter.getCount() == waiting + 1 && h.adapter.waiting().get(0).unsure(),
                    "an unconfirmed send keeps its words in the chat");
            for (int i = 0; i < 4; i++) h.view.refreshSend();
            check(session.sent.size() == 1, "the unconfirmed text is never sent again by the view");
            // The like is one ordinary text request, once, through the same path.
            input.setText("");
            check(send.getText().toString().equals(NativeSendBar.LIKE) && send.isEnabled(), "empty again: like offered");
            send.performClick();
            check(session.sent.size() == 1, "a tap right after a send is still that tap");
            try { Thread.sleep(520); } catch (InterruptedException never) { throw new AssertionError(never); }
            check(send.performClick() && session.sent.size() == 2 && session.sent.get(1).equals(SECOND.threadId + "|" + NativeSendBar.LIKE),
                    "the like goes as one text");
            check(h.adapter.waiting().get(1).words.equals(NativeSendBar.LIKE), "the like waits too");
            // Back out of the chat: the bar goes away.
            h.view.back();
            h.drain();
            check(h.adapter.waiting().isEmpty(), "the chat list shows no message on its way");
            check(bar.getVisibility() == View.GONE && !h.banner.getText().toString().equals(NativeSendBar.ENCRYPTED_NOTICE), "left the chat");
        }
        // Holding a message in an allowed encrypted chat offers reactions to send, and nothing local.
        ScriptedSender reacting = new ScriptedSender();
        senderForNext = reacting;
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            LinearLayout options = (LinearLayout) part(h.rootView, 8);
            TextView body = (TextView) h.row(0, null).getChildAt(4);
            body.performLongClick();
            check(h.overlay() == null, "nothing before the thread is known to be sendable");
            reacting.checks.remove(0).accept(Kind.ENCRYPTED);
            body.performLongClick();
            check(h.overlay() != null && options.getVisibility() == View.GONE, "the overlay, not the old panel");
            check("Reply,More".equals(labels(h.bar())), "reply, with a bump under More: " + labels(h.bar()));
            check("\u2764\uFE0F,\uD83D\uDE06,\uD83D\uDE2E,\uD83D\uDE22,\uD83D\uDE21,\uD83D\uDC4D,+".equals(labels(h.pill())),
                    "six reactions in order and a plus: " + labels(h.pill()));
            LinearLayout hiddenBar = (LinearLayout)part(h.rootView, 7);
            check(hiddenBar.getVisibility()==View.INVISIBLE, "the composer keeps its place, out of sight");
            ((LinearLayout)hiddenBar.getChildAt(1)).getChildAt(1).performClick();
            h.view.refreshSend();
            check(reacting.sent.isEmpty() && hiddenBar.getVisibility()==View.INVISIBLE && h.overlay() != null,
                    "a stale composer press cannot send under the overlay, and the composer stays put");
            ((TextView) h.pill().getChildAt(0)).performClick();
            check(hiddenBar.getVisibility() == View.VISIBLE, "closing restores the editor");
            check(reacting.sent.size() == 1 && reacting.sent.get(0).startsWith(SECOND.threadId + "|react|")
                    && reacting.sent.get(0).endsWith("|\u2764\uFE0F") && h.overlay() == null, "one reaction request, closed");
            body.performLongClick();
            check(h.overlay() != null, "the message still opens while it is in flight");
            ((TextView) h.pill().getChildAt(1)).performClick();
            check(reacting.sent.size() == 1, "no second reaction on it until the first is answered");
            if (h.overlay() != null) h.view.back();
            reacting.outcomes.put(1L, new NativeSendFlow.Outcome("confirmed", null, 0));
            h.view.refreshSend();
            body.performLongClick();
            check(h.overlay() != null, "it opens again once the first request ended");
            for (int i = 0; i < h.pill().getChildCount(); i++)
                check(!h.pill().getChildAt(i).getContentDescription().toString().startsWith("Remove your"),
                        "do not offer to remove a reaction the saved message does not have");
            h.tap("More");
            check(reacting.sent.size() == 1, "looking under More sends nothing");
            TextView bump = h.button("Bump");
            bump.performClick();
            bump.performClick();
            check(reacting.sent.size() == 2 && reacting.sent.get(1).startsWith(SECOND.threadId + "|bump|") && h.overlay() == null,
                    "one bump of that message, closed: " + reacting.sent);
        }
        // An allowed plain conversation offers the same reactions.
        ScriptedSender plainChat = new ScriptedSender();
        senderForNext = plainChat;
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            plainChat.checks.remove(0).accept(Kind.PLAIN);
            ((TextView) h.row(0, null).getChildAt(4)).performLongClick();
            check(h.overlay() != null && plainChat.sent.isEmpty(), "plain reactions need a deliberate press");
            check("Reply".equals(labels(h.bar())), "no bump outside encrypted chats: " + labels(h.bar()));
            TextView like = (TextView) h.pill().getChildAt(5);
            like.performClick();
            like.performClick();
            check(plainChat.sent.size()==1 && plainChat.sent.get(0).endsWith("|\uD83D\uDC4D") && h.overlay()==null,
                    "plain reaction queued once");
        }
        ScriptedSender removeMine = new ScriptedSender();
        senderForNext = removeMine;
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            NativeInbox.Message selected = new NativeInbox.Message("target", SECOND.threadId, "sender", "Test", 1L,
                    null, null, null, false, -1, null, false, NativeInbox.KIND_TEXT, false, false, "\uD83D\uDE02 1", null, false, "\uD83D\uDE02");
            h.complete(SECOND.threadId, null, page(null,selected));
            removeMine.checks.remove(0).accept(Kind.PLAIN);
            ((TextView)h.row(0,null).getChildAt(4)).performLongClick();
            check(h.pill().getChildCount() == 8, "a reaction of mine outside the six has its own place");
            TextView chosen = (TextView) h.pill().getChildAt(6);
            check(chosen.getContentDescription().toString().equals("Remove your reaction \uD83D\uDE02")
                    && chosen.getBackground()!=null && h.pill().getChildAt(0).getBackground()==null, "my saved reaction is marked");
            chosen.performClick();
            chosen.performClick();
            check(removeMine.sent.size()==1 && removeMine.sent.get(0).endsWith("|target|"),
                    "tap my reaction to remove it once");
        }
        ScriptedSender heart = new ScriptedSender();
        senderForNext = heart;
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            // Saved without the presentation selector the quick row writes.
            NativeInbox.Message selected = new NativeInbox.Message("target", SECOND.threadId, "sender", "Test", 1L,
                    null, null, null, false, -1, null, false, NativeInbox.KIND_TEXT, false, false, "\u2764 1", null, false, "\u2764");
            h.complete(SECOND.threadId, null, page(null,selected));
            heart.checks.remove(0).accept(Kind.ENCRYPTED);
            ((TextView)h.row(0,null).getChildAt(4)).performLongClick();
            check(h.pill().getChildCount() == 7 && h.pill().getChildAt(0).getBackground() != null
                    && h.pill().getChildAt(0).getContentDescription().toString().startsWith("Remove your reaction"),
                    "the heart is marked however it was saved");
            ((TextView) h.pill().getChildAt(0)).performClick();
            check(heart.sent.size() == 1 && heart.sent.get(0).endsWith("|target|"), "and tapping it removes it");
        }
        // Encrypted groups are still read-only.
        ScriptedSender group = new ScriptedSender();
        senderForNext = group;
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            LinearLayout bar = (LinearLayout) part(h.rootView, 7);
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            group.checks.remove(0).accept(Kind.READ_ONLY);
            check(bar.getVisibility() == View.GONE && group.sent.isEmpty(), "no bar for an encrypted group");
        }
        // No sender at all: the view is unchanged.
        try (Inbox h = new Inbox()) {
            check(h.rootView.getChildCount() == 4, "no bar without a sender");
        }
    }

    private static boolean touch(View row, int action, int dx, int dy, int elapsed) {
        return row.dispatchTouchEvent(new MotionEvent(action, 100+dx, 40+dy, elapsed, 1));
    }

    private static void dragReply(View row, int dx, int dy, int elapsed) {
        touch(row, MotionEvent.ACTION_DOWN, 0, 0, 0);
        touch(row, MotionEvent.ACTION_MOVE, dx, dy, elapsed);
        touch(row, MotionEvent.ACTION_UP, dx, dy, elapsed+10);
    }

    private static void signedInSwipesAndPicker() {
        for (Kind route : new Kind[]{Kind.ENCRYPTED, Kind.PLAIN}) {
            ScriptedSender session = new ScriptedSender();
            senderForNext = session;
            ArrayDeque<Consumer<String>> emoji = new ArrayDeque<>();
            featuresForNext = new NativeInboxView.Features() {
                public void avatar(TextView view, String thread) {}
                public void openMedia(NativeInbox.Message message) {}
                public void pick(String thread, NativeSendBar bar) {}
                public void pickEmoji(Consumer<String> accept) { emoji.add(accept); }
                public int accent(String thread) { return Palette.LIGHT.outgoing; }
                public void details(String thread, Runnable refresh, Runnable search) {}
                public void dispose() {}
            };
            try (Inbox h = new Inbox()) {
                h.complete(null,null,page(null,SECOND,FIRST));
                h.row(0,null).performClick();
                h.drain();
                NativeInbox.Message own = new NativeInbox.Message("mine",SECOND.threadId,"local-owner","own text",20);
                h.complete(SECOND.threadId,null,page(null,own,OLDER));
                session.checks.remove(0).accept(route);
                LinearLayout bar=(LinearLayout)part(h.rootView, 7);
                LinearLayout panel=(LinearLayout)((LinearLayout)bar.getChildAt(0)).getChildAt(1);
                TextView quote=(TextView)panel.getChildAt(0);
                LinearLayout entry=(LinearLayout)bar.getChildAt(1);
                EditText input=(EditText)entry.getChildAt(4);
                input.setText("abcde");
                input.setSelection(1,4);
                LinearLayout row=h.row(0,null);
                TextView body=(TextView)row.getChildAt(4);
                dragReply(row,25,0,80);
                dragReply(row,-80,0,80);
                dragReply(row,55,80,80);
                dragReply(row,85,1,500);
                body.setHasSelectionForTest(true);
                dragReply(row,85,1,100);
                body.setHasSelectionForTest(false);
                check(panel.getVisibility()==View.GONE && body.getTranslationX()==0,"no reply on scroll, selection, hold or short drag");
                touch(row,MotionEvent.ACTION_DOWN,0,0,0);
                check(touch(row,MotionEvent.ACTION_MOVE,90,0,100) && body.getTranslationX()==72,"drag is visibly bounded");
                row.dispatchTouchEvent(new MotionEvent(MotionEvent.ACTION_MOVE,190,40,120,2));
                touch(row,MotionEvent.ACTION_UP,90,0,142);
                android.animation.ValueAnimator.lastForTest.advanceForTest(1);
                check(body.getTranslationX()==0 && panel.getVisibility()==View.GONE,"multi-touch cancels");
                touch(row, MotionEvent.ACTION_DOWN,0,0,0);
                touch(row, MotionEvent.ACTION_MOVE,70,0,90);
                h.row(1,row);
                touch(row, MotionEvent.ACTION_UP,70,0,100);
                check(panel.getVisibility()==View.GONE && body.getTranslationX()==0,"recycled gesture cannot choose another message");
                // A finger's arc: more sideways than down is still a reply.
                dragReply(row,-80,55,80);
                check(panel.getVisibility()==View.VISIBLE && quote.getText().toString().contains("own text"),"drag own bubble inward to reply");
                h.view.back();
                row=h.row(0,row);
                row.setLayoutDirection(View.LAYOUT_DIRECTION_RTL);
                dragReply(row,-80,0,80);
                check(panel.getVisibility()==View.VISIBLE && quote.getText().toString().contains("earlier"),"RTL reverses the inward gesture");
                h.view.back();
                row.setLayoutDirection(0);
                dragReply(row,80,0,80);
                check(panel.getVisibility()==View.VISIBLE && quote.getText().toString().contains("earlier")
                        && "abcde".contentEquals(input.getText()) && session.sent.isEmpty(),"incoming swipe keeps text, sends nothing");
                input.setSelection(1,4);
                entry.getChildAt(5).performClick();
                emoji.remove().accept("🚲");
                check("a🚲e".contentEquals(input.getText()) && input.getSelectionStart()==3,"emoji replaces selection once");
                h.view.back();
                NativeSendFlow.Kind other = route == NativeSendFlow.Kind.PLAIN ? NativeSendFlow.Kind.ENCRYPTED : NativeSendFlow.Kind.PLAIN;
                for (NativeSendFlow.Kind found : new NativeSendFlow.Kind[]{other, route}) {
                    // A lost connection comes back with a new check of the chat, at any moment.
                    if (found == route) {
                        session.revision++;
                        h.view.refreshSend();
                        session.checks.remove(0).accept(route);
                        input.setText("ae");
                        input.setSelection(1);
                    }
                    entry.getChildAt(5).performClick();
                    body.performLongClick();
                    h.tap("+");
                    touch(row,MotionEvent.ACTION_DOWN,0,0,0);
                    touch(row,MotionEvent.ACTION_MOVE,80,0,80);
                    session.revision++;
                    h.view.refreshSend();
                    session.checks.remove(0).accept(found);
                    touch(row,MotionEvent.ACTION_UP,80,0,90);
                    if (found == other) {
                        emoji.remove().accept("🌎");
                        emoji.remove().accept("👍");
                        // The other kind has a draft of its own, which is empty.
                        check(input.getText().length()==0 && session.sent.isEmpty() && panel.getVisibility()==View.GONE,
                                "reply swipe, emoji and reaction begun for one kind of chat do not act in another");
                    } else {
                        check(panel.getVisibility()==View.VISIBLE, "a swipe goes on over a check that changed nothing");
                        emoji.remove().accept("🌎");
                        emoji.remove().accept("👍");
                        check("a🌎e".contentEquals(input.getText()) && session.sent.size()==1,
                                "and so do the emoji and the reaction being picked: " + input.getText() + session.sent);
                    }
                }
            } finally { senderForNext=null; featuresForNext=null; }
        }
    }

    private static Inbox signedIn(ScriptedSender session, NativeInbox.Message... chats) {
        detailed.clear();
        optioned.clear();
        settingsOpened = 0;
        searches.clear();
        senderForNext = session;
        featuresForNext = signedInFeatures();
        try {
            Inbox h = new Inbox();
            h.complete(null, null, page(null, chats));
            return h;
        } finally { senderForNext = null; featuresForNext = null; }
    }

    private static void signedInListHeader() {
        NativeInbox.Message today = new NativeInbox.Message("mid:today", "today", "sender:1", "now",
                System.currentTimeMillis());
        try (Inbox h = signedIn(new ScriptedSender(), today, SECOND)) {
            check(h.back.getVisibility() == View.GONE, "no back arrow over the signed-in chat list");
            action(h.messages, false);
            check(h.banner.getVisibility() == View.GONE && h.banner.getText().length() == 0, "no standing line");
            check(h.searchMessages.getVisibility() == View.GONE, "no message search without words");
            check(!h.title.isClickable() && h.title.getContentDescription() == null, "the list title is a title");

            // Each row says when, today as the time and long ago as the date.
            TextView stamp = (TextView) ((LinearLayout) ((LinearLayout) h.row(0, null).getChildAt(1)).getChildAt(0))
                    .getChildAt(2);
            check(stamp.getText().toString().matches("[0-2][0-9]:[0-5][0-9]"), "the time today " + stamp.getText());
            LinearLayout old = h.row(1, null);
            stamp = (TextView) ((LinearLayout) ((LinearLayout) old.getChildAt(1)).getChildAt(0)).getChildAt(2);
            check("Jan 1, 1970".contentEquals(stamp.getText())
                    && old.getContentDescription().toString().endsWith("Jan 1, 1970"), "the date with its year");

            // The times are redrawn when the day turns, and the wait is set again each time.
            View header = ((LinearLayout) part(h.rootView, 0)).getChildAt(0);
            check(header.runDelayed() && header.runDelayed(), "waits for the next day");

            check(headerAction(h, SETTINGS) == null, "no gear: Settings is under Menu");
            tab(h, 1).performClick();
            menuRow(h, SETTINGS).performClick();
            check(settingsOpened == 1 && h.exits == 0, "Menu opens Settings over the list");
        }
        try (Inbox h = signedIn(new ScriptedSender(), SECOND)) {
            h.view.back();
            check(h.exits == 1, "system Back leaves the list as before");
        }
    }

    private static CharSequence excerpt(LinearLayout row) {
        return ((TextView) ((LinearLayout) ((LinearLayout) row.getChildAt(1)).getChildAt(1)).getChildAt(0)).getText();
    }

    private static void signedInListSaysWhoIsBeingTyped() {
        String[][] typing = {null};
        featuresForNext = new NativeInboxView.Features() {
            public void avatar(TextView view, String thread) {}
            public void openMedia(NativeInbox.Message row) {}
            public void pick(String thread, NativeSendBar bar) {}
            public int accent(String thread) { return Palette.LIGHT.outgoing; }
            public void details(String thread, Runnable refresh, Runnable search) {}
            public void dispose() {}
            public String[] typingThreads() { return typing[0]; }
        };
        senderForNext = new ScriptedSender();
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null, FIRST, SECOND));
            // The double shows one real row beside its own stand-in.
            LinearLayout shown = h.row(1, null);
            h.rows.showNextRowForTest(shown);
            String before = excerpt(shown).toString(), said = shown.getContentDescription().toString();
            h.drain();
            typing[0] = new String[] {SECOND.threadId};
            h.view.refreshSend();
            check("Typing…".contentEquals(excerpt(shown)), "the row says who is being typed to " + excerpt(shown));
            check(shown.getContentDescription().toString().contains("Typing…"), "and reads it out");
            check(!"Typing…".contentEquals(excerpt(h.row(0, null))), "no other row");
            check("Typing…".contentEquals(excerpt(h.row(1, null))), "a row drawn later says it too");
            typing[0] = null;
            h.view.refreshSend();
            check(before.contentEquals(excerpt(shown)) && said.contentEquals(shown.getContentDescription()),
                    "the preview returns");
            check(h.worker.isEmpty(), "typing reads nothing");
        } finally { senderForNext = null; featuresForNext = null; }
    }

    /** The picture, name and word on encryption stand above the first message, and only there. */
    private static void aChatOpensWithItsHead() {
        ArrayList<String> pages = new ArrayList<>();
        ArrayList<Runnable> own = new ArrayList<>();
        Runnable[] restoring = {null};
        featuresForNext = new NativeInboxView.Features() {
            public Runnable restoring() { return restoring[0]; }
            public void avatar(TextView view, String thread) {}
            public void openMedia(NativeInbox.Message row) {}
            public void pick(String thread, NativeSendBar bar) {}
            public int accent(String thread) { return Palette.LIGHT.outgoing; }
            public void details(String thread, Runnable refresh, Runnable search) {}
            public void dispose() {}
            public void profile(String thread, Consumer<Runnable> open) { open.accept(() -> pages.add(thread)); }
            public void ownChat(String thread, Runnable yes) { own.add(yes); }
        };
        senderForNext = new ScriptedSender();
        try (Inbox h = new Inbox()) {
            NativeInbox.Message chat = new NativeInbox.Message("c", "9", "8", "hello", 20, null, null, "Ada", true, 0, null, true);
            NativeInbox.Message hello = new NativeInbox.Message("c", "9", "8", "hello", 20);
            h.complete(null, null, page(null, chat));
            h.row(0, null).performClick();
            h.complete("9", null, page("older", hello));
            TextView call = find(h.rootView, "Call"), video = find(h.rootView, "Video");
            check(call.getVisibility() == View.VISIBLE && h.find.getVisibility() == View.GONE && h.find.isEnabled(),
                    "calls in the header, search in chat info");
            own.get(0).run();
            check(call.getVisibility() == View.GONE && video.getVisibility() == View.GONE, "nobody to call in the chat with yourself");
            check(h.adapter.getItemViewType(0) != 7, "older saved messages come first");
            h.controller.loadMore(NativeInboxController.Screen.HISTORY);
            h.complete("9", "older", page(null, new NativeInbox.Message("b", "9", "8", "first", 10)));
            check(h.adapter.getItemViewType(0) == 7 && h.adapter.getItemViewType(1) != 7, "the first message has the head");
            LinearLayout both = (LinearLayout) h.adapter.getView(0, null, null);
            LinearLayout head = (LinearLayout) both.getChildAt(0);
            check("Ada".contentEquals(((TextView) head.getChildAt(1)).getText())
                    && head.getChildAt(3).getVisibility() == View.VISIBLE && both.getChildCount() == 2, "name and encryption");
            head.getChildAt(2).performClick();
            check(pages.equals(java.util.Collections.singletonList("9")), "View profile opens the page");
            check(head.getChildAt(4).getVisibility() == View.GONE && head.getChildAt(5).getVisibility() == View.GONE,
                    "nothing to restore, nothing said of it");
            restoring[0] = () -> pages.add("restore");
            h.view.refreshOlder(false);
            check("Restore now".contentEquals(((TextView) head.getChildAt(5)).getText())
                    && head.getChildAt(4).getVisibility() == View.VISIBLE, "messages before the saved ones can be had");
            head.getChildAt(5).performClick();
            check(pages.contains("restore"), "with the PIN");
            restoring[0] = null;
            h.view.refreshOlder(false);
            check(head.getChildAt(5).getVisibility() == View.GONE, "and once they are, it goes");
        } finally { senderForNext = null; featuresForNext = null; }
    }

    private static void signedInListShowsAndClearsUnreadMarks() {
        ArrayList<String> asked = new ArrayList<>(), openedChats = new ArrayList<>();
        NativeInbox.Message marked = SECOND.with(null, NativeInbox.Activity.EMPTY);
        marked.marked = true;
        featuresForNext = new NativeInboxView.Features() {
            public void avatar(TextView view, String thread) {}
            public void openMedia(NativeInbox.Message row) {}
            public void pick(String thread, NativeSendBar bar) {}
            public int accent(String thread) { return Palette.LIGHT.outgoing; }
            public void details(String thread, Runnable refresh, Runnable search) {}
            public void dispose() {}
            public void listMenu(String thread, boolean unread, Runnable refresh, Runnable search) {
                asked.add(thread + " " + unread);
            }
            public void opened(String thread) { openedChats.add(thread); }
        };
        senderForNext = new ScriptedSender();
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null, FIRST, marked));
            LinearLayout read = h.row(0, null), unread = h.row(1, null);
            check(read.getChildAt(2).getVisibility() == View.GONE && unread.getChildAt(2).getVisibility() == View.VISIBLE,
                    "a marked chat carries the unread dot");
            check(unread.getContentDescription().toString().contains("Marked unread")
                    && !read.getContentDescription().toString().contains("unread"), "and says so");
            NativeInbox.Message several = new NativeInbox.Message("m", "9", "8", "text", 20, null, null, "Ada", true, 2, null, true);
            NativeInbox.Message many = new NativeInbox.Message("m", "9", "8", "text", 20, null, null, "Ada", true, 120, null, true);
            NativeInbox.Message one = new NativeInbox.Message("m", "9", "8", "text", 20, null, null, "Ada", true, 1, null, true);
            NativeInbox.Message post = new NativeInbox.Message("m", "9", "8", "text", 20, null, null, "Ada", true, 0, null, true);
            post.cardOnly = true;
            check("2 new messages".equals(NativeWebInbox.preview(several, false))
                    && "99+ new messages".equals(NativeWebInbox.preview(many, false))
                    && !NativeWebInbox.preview(one, false).contains("new message"), "several new messages are counted");
            check("You sent an attachment.".equals(NativeWebInbox.preview(post, true)), "a shared post is an attachment");
            check(read.performLongClick() && unread.performLongClick()
                    && asked.equals(java.util.Arrays.asList(FIRST.threadId + " false", SECOND.threadId + " true")),
                    "the menu knows which it is " + asked);
            check(openedChats.isEmpty(), "a held chat stays closed");
            unread.performClick();
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, SECOND));
            check(openedChats.equals(java.util.Collections.singletonList(SECOND.threadId)), "opening tells it once " + openedChats);
        } finally { senderForNext = null; featuresForNext = null; }
    }

    private static TextView unreadButton(Inbox h) {
        LinearLayout searching = (LinearLayout) part(h.rootView, 1);
        return (TextView) ((LinearLayout) searching.getChildAt(0)).getChildAt(2);
    }

    private static void signedInUnreadChats() {
        try (Inbox h = signedIn(new ScriptedSender(), SECOND, FIRST)) {
            TextView button = unreadButton(h);
            check(button.getVisibility() == View.VISIBLE && "Unread".contentEquals(button.getText())
                    && "Show unread chats only".contentEquals(button.getContentDescription()), "beside the search box");
            button.performClick();
            check(h.controller.state().list == NativeInboxController.ThreadList.UNREAD, "the unread chats");
            h.drain();
            h.complete(null, null, page(null));
            check(h.requestedList == NativeInboxController.ThreadList.UNREAD && h.requestedList.code == 4,
                    "read from the saved inbox");
            check("Unread".contentEquals(h.title.getText()), "named");
            h.notice("No unread chats");
            check(button.getVisibility() == View.GONE, "not offered inside itself");
            h.view.back();
            h.drain();
            check(h.controller.state().list == NativeInboxController.ThreadList.CHATS && h.exits == 0
                    && h.adapter.getCount() == 2, "Back returns to every chat as it was");
            check(button.getVisibility() == View.VISIBLE, "offered again");
        }
    }

    private static void messageSearchFromTheSearchBox() {
        try (Inbox h = signedIn(new ScriptedSender(), SECOND, FIRST)) {
            h.search.setText("  ");
            h.drain();
            check(h.searchMessages.getVisibility() == View.GONE, "spaces are not words");
            h.complete(null, null, page(null, SECOND));
            h.search.setText(QUERY);
            h.complete(null, null, page(null, SECOND));
            action(h.searchMessages, true);
            check(("Search messages for \u201c" + QUERY.trim() + "\u201d").contentEquals(h.searchMessages.getText())
                    && "android.widget.Button".contentEquals(h.searchMessages.getAccessibilityClassName()),
                    "names the words " + h.searchMessages.getText());
            h.searchMessages.performClick();
            h.drain();
            NativeInboxController.State state = h.controller.state();
            check(state.screen == NativeInboxController.Screen.SEARCH && state.searchThreadId == null
                    && QUERY.equals(state.messageQuery) && state.submitted, "searches every message for them");
            check(QUERY.contentEquals(h.search.getText()), "the words stay in the box");
            h.complete(null, null, page(null, SECOND));
            check(QUERY.equals(h.requestedQuery) && h.adapter.getCount() == 1, "the matches are read");
            check(h.searchMessages.getVisibility() == View.GONE && h.back.getVisibility() == View.VISIBLE,
                    "the search screen has its own way back");
            h.back.performClick();
            h.drain();
            check(h.controller.state().screen == NativeInboxController.Screen.THREADS
                    && QUERY.contentEquals(h.search.getText()), "back to the filtered list");
            action(h.searchMessages, true);
            check(h.back.getVisibility() == View.GONE, "and no arrow again");
            h.search.setText("");
            h.drain();
            check(h.searchMessages.getVisibility() == View.GONE, "cleared with the words");
        }
    }

    private static void chatDetailsFromTheChat() {
        ScriptedSender session = new ScriptedSender();
        try (Inbox h = signedIn(session, SECOND, FIRST)) {
            h.row(0, null).performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(null, SECOND, OLDER));
            session.checks.remove(0).accept(Kind.PLAIN);
            check(h.back.getVisibility() == View.VISIBLE, "a chat has its back arrow");
            check(h.title.isClickable() && "android.widget.Button".contentEquals(h.title.getAccessibilityClassName())
                    && h.title.getContentDescription().toString().equals(h.title.getText() + ", chat info"),
                    "the name is a button to the details");
            headerAction(h, "Chat info").performClick();
            h.title.performClick();
            check(detailed.size() == 2 && SECOND.threadId.equals(detailed.get(0).thread)
                    && SECOND.threadId.equals(detailed.get(1).thread), "both open the details of this chat");

            searches.get(1).run();
            h.drain();
            check(SECOND.threadId.equals(h.controller.state().searchThreadId)
                    && h.controller.state().screen == NativeInboxController.Screen.SEARCH,
                    "search from the details is find in conversation");
            check(!h.title.isClickable(), "the search heading opens nothing");
        }
        try (Inbox h = signedIn(new ScriptedSender(), SECOND, FIRST)) {
            check(h.row(0, null).performLongClick() && optioned.size() == 1 && detailed.isEmpty(),
                    "a held chat opens the short menu");
            searches.get(0).run();
            h.drain();
            check(SECOND.threadId.equals(h.controller.state().selectedThreadId), "searching opens the chat first");
            h.complete(SECOND.threadId, null, page(null, SECOND, OLDER));
            check(h.controller.state().screen == NativeInboxController.Screen.SEARCH
                    && SECOND.threadId.equals(h.controller.state().searchThreadId), "then searches it");
        }
        try (Inbox h = signedIn(new ScriptedSender(), SECOND)) {
            h.row(0, null).performLongClick();
            searches.get(0).run();
            h.drain();
            h.complete(SECOND.threadId, null, page(null));
            check(h.controller.state().screen == NativeInboxController.Screen.HISTORY, "nothing to search");
            h.notice("No messages to search yet.");
        }
        try (Inbox h = signedIn(new ScriptedSender(), SECOND)) {
            h.row(0, null).performLongClick();
            searches.get(0).run();
            h.drain();
            h.view.back();
            h.drain();
            h.worker.clear();
            h.row(0, null).performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(null, SECOND));
            check(h.controller.state().screen == NativeInboxController.Screen.HISTORY,
                    "a search left behind does not open later");
        }
        try (Inbox h = signedIn(new ScriptedSender(), SECOND)) {
            h.view.openDetails(SECOND.threadId);
            check(detailed.size() == 1 && SECOND.threadId.equals(detailed.get(0).thread),
                    "the details come back after a rotation");
        }
    }

    private static void signedInChatSearch() {
        senderForNext = new ScriptedSender();
        try (Inbox h = new Inbox()) {
            h.complete(null,null,page(THREADS,SECOND));
            h.search.setText("  member ");
            h.complete(null,null,page("filtered",FIRST));
            check("  member ".equals(h.requestedQuery) && h.adapter.getItem(0)==FIRST,
                    "keep a matching member outside the displayed heading and excerpt");
            action(h.more, false);
            h.rows.runPosted();
            h.drain();
            h.complete(null,"filtered",page(null,SECOND));
            check(h.adapter.getCount()==2 && h.adapter.getItem(1)==SECOND,"append filtered results");
            h.search.setText("missing");
            h.complete(null,null,page(null));
            h.notice("No matching chats.");
            h.search.setText("too long");
            h.complete(null,null,NativeInbox.Page.failure(NativeInbox.Error.INVALID_REQUEST));
            h.notice("Try a shorter search or change the text.");
            action(h.retry,false);
            h.search.setText("");
            h.complete(null,null,page(null,SECOND));
            check(h.adapter.getItem(0)==SECOND, "clear returns to normal listing");
        } finally { senderForNext=null; }
    }

    /** The server part of a chat search: what was asked, and what the test says came back. */
    private static final class ServerFeatures implements NativeInboxView.Features {
        final ArrayDeque<String> calls = new ArrayDeque<>();
        final java.util.Map<Long, String[]> answers = new java.util.HashMap<>();
        boolean online = true, pages = true, all;
        long last;
        public void avatar(TextView view, String thread) {}
        public void openMedia(NativeInbox.Message row) {}
        public void pick(String thread, NativeSendBar bar) {}
        public int accent(String thread) { return Palette.LIGHT.outgoing; }
        public void details(String thread, Runnable refresh, Runnable search) {}
        public void dispose() {}
        int found = NativeHistory.FINDING;
        String own = "Someone else";
        @Override public void ownName(java.util.function.Consumer<String> done) { done.accept(own); }
        @Override public int findMessage(String thread, String id, boolean ask) {
            check(all || SECOND.threadId.equals(thread), "in its own chat");
            calls.add((ask ? "find " : "look ") + id);
            return found;
        }
        @Override public boolean searchesServer() { return true; }
        @Override public long searchServer(String thread, String query) {
            check(all ? thread.isEmpty() : SECOND.threadId.equals(thread), "the open chat only");
            calls.add("search " + query);
            return online ? ++last : 0;
        }
        @Override public String[] serverSearchResult(long search) { return answers.get(search); }
        @Override public boolean serverSearchMore(long search) {
            calls.add("more " + search);
            if (pages) answers.remove(search);
            return pages;
        }
        @Override public void endServerSearch(long search) { calls.add("end " + search); }

        String asked() {
            String all = String.join(", ", calls);
            calls.clear();
            return all;
        }
    }

    private static final NativeInbox.Message MATCH = new NativeInbox.Message(
            "mid:match", SECOND.threadId, "sender:1", "saved some", 50);

    /** ID, time and whether it is saved here, for each match. */
    private static String[] matches(String state, boolean more, Object... hits) {
        ArrayList<String> out = new ArrayList<>(Arrays.asList(state, more ? "1" : "0"));
        for (int i = 0; i < hits.length; i += 3) {
            out.addAll(Arrays.asList((String) hits[i], String.valueOf(hits[i + 1]), "Ada", "server some",
                    (Boolean) hits[i + 2] ? "1" : "0"));
        }
        return out.toArray(new String[0]);
    }

    private static String shown(Inbox h) {
        StringBuilder out = new StringBuilder();
        for (int i = 0; i < h.adapter.getCount(); i++) {
            out.append(i == 0 ? "" : " ").append(((NativeInbox.Message) h.adapter.getItem(i)).id);
        }
        return out.toString();
    }

    private static Inbox openFind(ServerFeatures server, ScriptedSender session, boolean encrypted) {
        senderForNext = session;
        featuresForNext = server;
        Inbox h = new Inbox();
        NativeInbox.Message thread = new NativeInbox.Message(SECOND.id, SECOND.threadId, "sender", "head", 10,
                null, NativeInbox.Activity.EMPTY, "Synthetic chat", encrypted, 0);
        h.complete(null, null, page(null, thread));
        h.row(0, null).performClick();
        h.drain();
        h.complete(SECOND.threadId, null, page(null, SECOND, OLDER));
        h.find.performClick();
        h.drain();
        return h;
    }

    private static void type(Inbox h, String text) {
        h.search.typeForTest(text);
        h.drain();
        // A read for the letters before was given up and reads nothing.
        int reads = h.reads;
        while (h.worker.size() > 1) h.worker.remove().run();
        h.drain();
        check(h.reads == reads, "only the newest words are read");
    }

    /** The answer arrives at the next poll. */
    private static void arrive(Inbox h, ServerFeatures server, long search, String[] answer) {
        server.answers.put(search, answer);
        check(h.status.runDelayed(), "polling while a request is open");
        h.drain();
    }

    private static void layoutAtEnd(Inbox h) {
        h.drain();
        h.rows.runPosted();
        h.drain();
    }

    /** Typing in the search of all chats, words in bold, and a chat with more on the server. */
    private static void searchOfAllChats() {
        ServerFeatures server = new ServerFeatures();
        server.all = true;
        senderForNext = new ScriptedSender();
        featuresForNext = server;
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null, SECOND, FIRST));
            h.search.setText("some");
            h.complete(null, null, page(null, SECOND));
            h.searchMessages.performClick();
            h.drain();
            check("search some".equals(server.asked()), "asked with the tap");
            h.complete(null, null, page(null, MATCH));
            android.text.SpannableString body = (android.text.SpannableString) ((TextView) h.row(0, null).getChildAt(1)).getText();
            check("saved some".equals(body.toString()) && body.spans.size() == 1 && body.spans.get(0)[0].equals(6)
                    && body.spans.get(0)[1].equals(10), "the word is marked");
            arrive(h, server, 1, new String[] {"done", "0", FIRST.threadId, "90", "Pat", "", "7",
                    SECOND.threadId, "80", "Ada", "", "1"});
            check(("chat:" + FIRST.threadId + " mid:match").equals(shown(h)), "only what is not listed: " + shown(h));
            LinearLayout chat = h.row(0, null);
            check(chat.getContentDescription().toString().startsWith("Search in Pat")
                    && "7 matches on Messenger".contentEquals(((TextView) chat.getChildAt(1)).getText().toString()), "how many");
            server.all = false;
            chat.performClick();
            h.drain();
            check(h.controller.state().screen == NativeInboxController.Screen.HISTORY
                    && FIRST.threadId.equals(h.controller.state().selectedThreadId), "opens the chat");
        } finally { senderForNext = null; featuresForNext = null; }
    }

    private static void signedInServerSearch() {
        ServerFeatures server = new ServerFeatures();
        ScriptedSender session = new ScriptedSender();
        try (Inbox h = openFind(server, session, false)) {
            type(h, "s");
            check(!h.search.runDelayed() && server.calls.isEmpty(), "one character asks nothing");
            type(h, "so");
            type(h, "som");
            type(h, "some");
            check(server.calls.isEmpty() && !h.worker.isEmpty(), "every letter searches this phone and asks nobody");
            h.complete(SECOND.threadId, null, page(null, MATCH));
            check("mid:match".equals(shown(h)), "no wait for the pause");
            check(h.search.runDelayed() && !h.search.runDelayed(), "one pause");
            h.drain();
            check("search some".equals(server.asked()), "one request for the word");
            check("mid:match".equals(shown(h)), "saved matches show without waiting");
            h.notice("1 matches shown · Searching older messages…");
            check(h.status.runDelayed(), "poll");
            h.drain();
            h.notice("1 matches shown · Searching older messages…");
            arrive(h, server, 1, matches("done", false,
                    "mid:far", 20, false, "mid:new", 60, true, "mid:match", 50, true));
            check("mid:new mid:match mid:far".equals(shown(h)), "one list in time order: " + shown(h));
            check(h.adapter.getItem(1) == MATCH, "the saved row stands for the server's copy");
            h.notice("3 matching messages");
            h.submit.performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(null, MATCH));
            check(server.calls.isEmpty() && "mid:new mid:match mid:far".equals(shown(h)),
                    "the same text is not asked twice");
            layoutAtEnd(h);
            check(server.calls.isEmpty(), "no more was offered");

            h.rows.setSelectionFromTop(1, -7);
            h.drain();
            for (int i = 0; i < 3; i++) {
                String label = h.row(i, null).getContentDescription().toString();
                check(label.startsWith("Open matching message from Ada · ") || i == 1, "all alike: " + label);
                check(!label.contains(SECOND.threadId) && !label.contains(MATCH.senderId), "no ids: " + label);
            }

            // One that is not saved is fetched first; its row says so and the results stay.
            h.row(2, null).performClick();
            check("find mid:far".equals(server.asked()) && h.worker.isEmpty(), "asked once, no history read");
            check(h.row(2, null).getContentDescription().toString().contains("Opening…"), "said in its row");
            h.row(2, null).performClick();
            check(server.calls.isEmpty(), "a second tap asks nothing");
            check(h.status.runDelayed() && "look mid:far".equals(server.asked()) && h.worker.isEmpty(), "waits");
            server.found = NativeHistory.GONE;
            check(h.status.runDelayed(), "looks again");
            server.asked();
            h.notice("Couldn’t open this message. Tap it to try again.");
            check(!h.row(2, null).getContentDescription().toString().contains("Opening…") && h.worker.isEmpty(),
                    "stays on the results");

            // Another tap on a saved one gives up the wait.
            server.found = NativeHistory.FINDING;
            h.row(2, null).performClick();
            h.row(0, null).performClick();
            server.asked();
            h.drain();
            check(!h.status.runDelayed() && server.calls.isEmpty(), "no longer waited for");
            h.complete(SECOND.threadId, null, page(null,
                    new NativeInbox.Message("mid:new", SECOND.threadId, "sender:1", "whole", 60)));
            check("mid:new".equals(h.requestedMessage), "opened at the message");
            h.view.back();
            h.drain();
            check("mid:new mid:match mid:far".equals(shown(h)) && server.calls.isEmpty(), "kept");

            // Its page is saved, and the results are read again, before anybody looks.
            h.row(2, null).performClick();
            server.answers.put(1L, matches("done", false,
                    "mid:far", 20, true, "mid:new", 60, true, "mid:match", 50, true));
            NativeInbox.Changes.publish("/fixture/inbox.sqlite", "local-owner");
            h.drain();
            h.complete(SECOND.threadId, null, page(null, MATCH));
            check(h.row(2, null).getContentDescription().toString().contains("Opening…"), "still on its way");
            server.found = NativeHistory.FOUND;
            check(h.status.runDelayed(), "it came");
            server.asked();
            h.drain();
            h.complete(SECOND.threadId, null, page(null,
                    new NativeInbox.Message("mid:far", SECOND.threadId, "sender:1", "whole", 20)));
            check("mid:far".equals(h.requestedMessage), "opened at the older message");
            h.view.back();
            h.drain();
            check("mid:new mid:match mid:far".equals(shown(h)) && server.calls.isEmpty(), "kept again");

            // An unsent message takes its match with it.
            server.answers.put(1L, matches("done", false, "mid:new", 60, true));
            NativeInbox.Changes.publish("/fixture/inbox.sqlite", "local-owner");
            h.drain();
            h.drain();
            check("mid:new mid:match".equals(shown(h)) && server.calls.isEmpty(), "reread, not asked: " + shown(h));

            type(h, "somet");
            check("end 1".equals(server.asked()) && shown(h).isEmpty(), "a new text drops the old matches");
            check(h.search.runDelayed(), "pause");
            h.drain();
            h.complete(SECOND.threadId, null, page(null, MATCH));
            server.asked();
            type(h, "someth");
            check("end 2".equals(server.asked()), "superseded");
            check(h.search.runDelayed(), "pause");
            h.drain();
            h.complete(SECOND.threadId, null, page(null, MATCH));
            server.answers.put(2L, matches("done", false, "mid:late", 1, false));
            arrive(h, server, 3, matches("done", true, "mid:old1", 40, false));
            check("mid:match mid:old1".equals(shown(h)), "a late answer is dropped: " + shown(h));
            server.asked();

            // The next page only near the end, one at a time.
            layoutAtEnd(h);
            check("more 3".equals(server.asked()), "near the end");
            layoutAtEnd(h);
            check(server.calls.isEmpty(), "one page at a time");
            arrive(h, server, 3, matches("failed", true, "mid:old1", 40, false));
            h.notice("Couldn’t load more matches");
            layoutAtEnd(h);
            check(server.calls.isEmpty() && "mid:match mid:old1".equals(shown(h)), "no retry by itself");
            action(h.retry, true);
            server.pages = server.online = false;
            h.retry.performClick();
            h.drain();
            check("more 3, search someth".equals(server.asked())
                    && "mid:match mid:old1".equals(shown(h)), "offline keeps the page that came");
            server.pages = server.online = true;
            h.retry.performClick();
            h.drain();
            check("more 3".equals(server.asked()), "that page again");
            arrive(h, server, 3, matches("done", false, "mid:old1", 40, false, "mid:old2", 30, false));
            check("mid:match mid:old1 mid:old2".equals(shown(h)), "added");
            layoutAtEnd(h);
            check(server.calls.isEmpty(), "no more");

            type(h, "other");
            server.asked();
            h.submit.performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(null, MATCH));
            { String got = server.asked(); check("search other".equals(got), "Search asks at once: " + got); }
            check(!h.search.runDelayed(), "and cancels the pause");
            arrive(h, server, 4, matches("failed", false));
            h.notice("Couldn’t search older messages");
            check("mid:match".equals(shown(h)), "saved matches stay");
            action(h.retry, true);
            layoutAtEnd(h);
            check(server.calls.isEmpty(), "no retry loop");
            h.retry.performClick();
            h.drain();
            check("search other, end 4".equals(server.asked()), "one retry when asked");
            arrive(h, server, 5, matches("done", false));
            action(h.retry, false);
            h.notice("1 matching message");

            h.back.performClick();
            h.drain();
            check("end 5".equals(server.asked()) && h.search.getVisibility() == View.GONE,
                    "leaving search forgets it");
            check(session.sent.isEmpty(), "nothing is sent");
        } finally { senderForNext = null; featuresForNext = null; }

        ServerFeatures ours = new ServerFeatures();
        ours.own = "Ada";
        try (Inbox h = openFind(ours, new ScriptedSender(), false)) {
            type(h, "some");
            check(h.search.runDelayed(), "pause");
            h.drain();
            h.complete(SECOND.threadId, null, page(null, MATCH));
            arrive(h, ours, 1, matches("done", false, "mid:far", 20, false));
            check(h.row(1, null).getContentDescription().toString().startsWith("Open matching message from You · "),
                    "one of ours, wherever it was found");
        } finally { senderForNext = null; featuresForNext = null; }

        ServerFeatures offline = new ServerFeatures();
        offline.online = false;
        try (Inbox h = openFind(offline, new ScriptedSender(), false)) {
            type(h, "some");
            check(h.search.runDelayed(), "pause");
            h.drain();
            h.complete(SECOND.threadId, null, page(null, MATCH));
            h.notice("Couldn’t search older messages");
            check("mid:match".equals(shown(h)) && !h.status.runDelayed(), "nothing to wait for");
        } finally { senderForNext = null; featuresForNext = null; }

        ServerFeatures encrypted = new ServerFeatures();
        try (Inbox h = openFind(encrypted, new ScriptedSender(), true)) {
            type(h, "some");
            check(!h.search.runDelayed(), "an encrypted chat is searched on this phone only");
            h.submit.performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(null, MATCH));
            h.notice("1 matching message");
            check(encrypted.calls.isEmpty(), "and never asks the server");
        } finally { senderForNext = null; featuresForNext = null; }

        // Recreation keeps the matches and goes on waiting.
        ServerFeatures kept = new ServerFeatures();
        ScriptedSender sender = new ScriptedSender();
        Inbox first = openFind(kept, sender, false);
        type(first, "some");
        first.submit.performClick();
        first.drain();
        first.complete(SECOND.threadId, null, page(null, MATCH));
        NativeInboxController.SavedState saved = first.view.saveState();
        first.close();
        senderForNext = sender;
        featuresForNext = kept;
        try (Inbox h = new Inbox(saved)) {
            h.drain();
            check("mid:match".equals(shown(h)), "saved matches are back");
            arrive(h, kept, 1, matches("done", false, "mid:far", 20, false));
            check("mid:match mid:far".equals(shown(h)) && "search some".equals(kept.asked()), "no second request");
        } finally { senderForNext = null; featuresForNext = null; }
    }

    /** A group event is a grey line: no bubble, sender, avatar or action, and never the read mark. */
    private static void eventLines() {
        ScriptedSender sender = new ScriptedSender();
        senderForNext = sender;
        ArrayDeque<String> reads = new ArrayDeque<>(), avatars = new ArrayDeque<>();
        featuresForNext = new NativeInboxView.Features() {
            public void avatar(TextView view, String thread) { avatars.add(thread); }
            public void openMedia(NativeInbox.Message row) {}
            public void pick(String thread, NativeSendBar bar) {}
            public int accent(String thread) { return Palette.LIGHT.outgoing; }
            public void details(String thread, Runnable refresh, Runnable search) {}
            public void dispose() {}
            public void viewed(String thread, String id) { reads.add(id); }
        };
        String text = "Ada named the group <b>x</b> http://example.invalid";
        NativeInbox.Message event = new NativeInbox.Message("event", SECOND.threadId, "Ada", text, 12,
                null, null, null, false, -1, null, false, NativeInbox.KIND_EVENT, false, false, null);
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            featuresForNext = null;
            h.complete(null, null, page(null, SECOND));
            h.row(0, null).performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(HISTORY, event, SECOND, OLDER));
            sender.checks.remove(0).accept(Kind.PLAIN);
            avatars.clear();
            LinearLayout row = h.row(2, null);
            TextView line = (TextView) row.getChildAt(1);
            check(row.getChildCount() == 2 && text.contentEquals(line.getText()) && line.getBackground() == null
                    && !line.isTextSelectable() && avatars.isEmpty(), "a plain centred line and nothing else");
            check(line.getGravity() == android.view.Gravity.CENTER, "centred");
            LinearLayout options = (LinearLayout) part(h.rootView, 8);
            check(!line.performLongClick() && !row.performLongClick() && !line.performClick()
                    && !row.performClick() && options.getVisibility() == View.GONE && h.overlay() == null, "no actions");
            LinearLayout bar = (LinearLayout) part(h.rootView, 7);
            LinearLayout panel = (LinearLayout) ((LinearLayout) bar.getChildAt(0)).getChildAt(1);
            dragReply(row, 80, 0, 80);
            dragReply(row, -80, 0, 80);
            check(panel.getVisibility() == View.GONE, "no swipe to reply");
            dragReply(h.row(1, null), 80, 0, 80);
            check(panel.getVisibility() == View.VISIBLE, "the message above it does swipe");
            h.view.back();
            check(h.row(1, row) != row && h.row(2, h.row(1, null)).getChildCount() == 2,
                    "a line and a bubble never share a holder");
            h.rows.setSelectionFromTop(1, 0);
            h.drain();
            h.rows.onWindowFocusChanged(true);
            h.rows.runPosted();
            check(reads.size() == 1 && SECOND.id.equals(reads.getFirst()),
                    "the read mark goes to the newest message, not the line after it");
        } finally { senderForNext = null; featuresForNext = null; }
    }

    /** A call that is over is a card on the caller's side, with a key that calls again. */
    private static void callCards() {
        ArrayDeque<String> calls = new ArrayDeque<>();
        senderForNext = new ScriptedSender();
        featuresForNext = new NativeInboxView.Features() {
            public void avatar(TextView view, String thread) {}
            public void openMedia(NativeInbox.Message row) {}
            public void pick(String thread, NativeSendBar bar) {}
            public int accent(String thread) { return Palette.LIGHT.outgoing; }
            public void details(String thread, Runnable refresh, Runnable search) {}
            public void dispose() {}
            public void call(String thread, boolean video) { calls.add(thread + " " + video); }
        };
        NativeInbox.Message ended = new NativeInbox.Message("call:7", SECOND.threadId, "Ada", "Audio call · 2 min 50 sec", 12,
                null, null, null, false, -1, null, false, NativeInbox.KIND_EVENT, false, false, null);
        NativeInbox.Message missed = new NativeInbox.Message("call:8", SECOND.threadId, "Ada", "Missed video call", 13,
                null, null, null, false, -1, null, false, NativeInbox.KIND_EVENT, false, false, null);
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null, SECOND));
            h.row(0, null).performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(HISTORY, missed, ended, OLDER));
            LinearLayout row = h.row(1, null);
            CallCard card = (CallCard) row.getChildAt(2);
            String said = words(card);
            check(row.getChildAt(1).getVisibility() == View.GONE && said.contains("Audio call") && said.contains("2 min 50 sec")
                    && said.contains("Call back") && !said.contains("·"), "what it was and how long: " + said);
            card.again.performClick();
            CallCard second = (CallCard) h.row(2, row).getChildAt(2);
            check(words(second).contains("Missed video call"), "a missed one says so");
            second.again.performClick();
            check((SECOND.threadId + " false").equals(calls.poll()) && (SECOND.threadId + " true").equals(calls.poll()), "it calls the same way again");
        } finally { senderForNext = null; featuresForNext = null; }
    }

    private static String words(View view) {
        if (view instanceof TextView) return ((TextView) view).getText() + "|";
        StringBuilder all = new StringBuilder();
        if (view instanceof android.view.ViewGroup) for (int i = 0; i < ((android.view.ViewGroup) view).getChildCount(); i++) {
            all.append(words(((android.view.ViewGroup) view).getChildAt(i)));
        }
        return all.toString();
    }

    private static void signedInReadActivity() {
        ScriptedSender sender = new ScriptedSender();
        senderForNext = sender;
        ArrayDeque<String> reads = new ArrayDeque<>();
        boolean[] active = {true}, muted = {true};
        featuresForNext = new NativeInboxView.Features() {
            public void avatar(TextView view, String thread) {}
            public void openMedia(NativeInbox.Message row) {}
            public void pick(String thread, NativeSendBar bar) {}
            public int accent(String thread) { return Palette.LIGHT.outgoing; }
            public void details(String thread, Runnable refresh, Runnable search) {}
            public void dispose() {}
            public void viewed(String thread, String id) { reads.add(thread + "|" + id); }
            public String[] typing(String thread) {
                return active[0] && SECOND.threadId.equals(thread) ? new String[0] : null;
            }
            public boolean muted(String thread) { return muted[0] && SECOND.threadId.equals(thread); }
        };
        // A disappearing message timer: the chat on screen, its header line and what was seen.
        String[] shown = {null};
        ArrayDeque<String> looked = new ArrayDeque<>();
        NativeInboxView.Expiry expiry = new NativeInboxView.Expiry() {
            public void show(String thread, Runnable changed) { shown[0] = thread; }
            public String line(String thread) { return SECOND.threadId.equals(thread) ? "Timer line" : null; }
            public void seen(String thread, String id) { looked.add(thread + "|" + id); }
        };
        try (Inbox h = new Inbox()) {
            senderForNext=null;
            featuresForNext=null;
            h.view.setExpiry(expiry);
            h.complete(null, null, page(null, SECOND, FIRST));
            check(!h.banner.getText().toString().contains("Timer line") && shown[0]==null, "no timer line in the list");
            h.row(0,null).performClick();
            h.drain();
            check(SECOND.threadId.equals(shown[0]), "the open chat is the one asked about");
            check(h.banner.getText().toString().endsWith("\nTimer line"), "timer line under the chat header");
            h.view.setExpiry(expiry);
            check(SECOND.threadId.equals(shown[0]), "a view restored into a chat asks again");
            NativeInbox.Message seen = new NativeInbox.Message("own",SECOND.threadId,"local-owner","sample",
                    1,null,null,null,false,-1,null,false,NativeInbox.KIND_TEXT,false,false,null,null,true);
            h.complete(SECOND.threadId,null,page(null,SECOND,seen));
            sender.checks.remove(0).accept(Kind.READ_ONLY);
            check("Typing…".contentEquals(h.row(h.adapter.getCount() - 1, null).getContentDescription()),
                    "typing visible even on a read-only chat, as a bubble at its end");
            check(!h.banner.getText().toString().contains("Typing"), "and not in the header too");
            check(h.banner.getText().toString().contains("Messages muted"), "on-device mute on the chat banner");
            muted[0]=false;
            h.view.refreshSend();
            check(!h.banner.getText().toString().contains("muted"),"unmute or expiry restores the banner");
            active[0]=false;
            h.view.refreshSend();
            check(h.adapter.getItemViewType(h.adapter.getCount() - 1) != 5, "the bubble goes when they pause");
            h.rows.onWindowFocusChanged(false);
            h.rows.runPosted();
            check(reads.isEmpty(), "opening in the background cannot mark a chat read");
            h.rows.setSelectionFromTop(0,0);
            h.rows.onWindowFocusChanged(true);
            h.rows.runPosted();
            check(reads.isEmpty(),"hidden newest message stays unread");
            h.rows.setSelectionFromTop(1,0);
            h.drain();
            h.rows.runPosted();
            h.rows.onWindowFocusChanged(true);
            h.rows.runPosted();
            check(reads.size()==1 && reads.getFirst().equals(SECOND.threadId+"|"+SECOND.id), "report one visible head only");
            check(looked.size()==1 && looked.getFirst().equals(reads.getFirst()), "seen once starts with the visible head");
            for (int again = 0; again < 2; again++) {
                NativeInbox.Message loved = new NativeInbox.Message("own",SECOND.threadId,"local-owner","sample",
                        1,null,null,null,false,-1,null,false,NativeInbox.KIND_TEXT,false,false,"❤️ 1",null,true);
                NativeInbox.Changes.publish("/fixture/inbox.sqlite", "local-owner");
                h.drain();
                h.complete(SECOND.threadId,null,page(null,SECOND,loved));
                h.rows.setSelectionFromTop(1,0);
                h.drain();
                h.rows.onWindowFocusChanged(true);
                h.rows.runPosted();
                check(reads.size()==2, "a reaction to an open chat is read too, once: " + reads);
            }
            LinearLayout row=h.row(0,null);
            TextView status=seenLine(row);
            check(status.getVisibility()==View.GONE,"seen is not written out before a tap");
            ((TextView) row.getChildAt(4)).performClick();
            h.row(0,row);
            check(status.getVisibility()==View.VISIBLE && "Seen".contentEquals(status.getText()),"a tap says seen");
            h.row(1,row);
            check(status.getVisibility()==View.GONE && status.getText().length()==0,"seen cleared on recycled row");
            java.util.function.Function<Boolean,NativeInbox.Message> group = unsent -> new NativeInbox.Message("own",SECOND.threadId,
                    "local-owner","sample",1,null,null,null,false,-1,null,false,NativeInbox.KIND_TEXT,false,unsent,null,null,
                    false,null,"Seen by Ada and Sam");
            check("Seen by Ada and Sam".equals(group.apply(false).with(null,null).seenBy), "readers survive local projections");
            NativeInbox.Message decorated = group.apply(false);
            decorated.mentions = new int[]{0,2};
            decorated.mentioned = new String[]{"9"};
            decorated.poll = new String[]{"1","q"};
            decorated.card = new LinkCard("t", "", "https://example.org/", "example.org", false, 1, false);
            decorated.delivered = true;
            decorated.readers = new String[]{"1","Ada"};
            decorated.moreReaders = 2;
            NativeInbox.Message copied = decorated.with(null,null);
            check(copied.delivered && copied.readers == decorated.readers && copied.moreReaders == 2,
                    "delivery state survives local projections");
            check(decorated.with(null,null).mentions != null && decorated.with(null,null).mentioned != null
                    && decorated.with(null,null).poll != null
                    && decorated.with(null,null).card != null,
                    "mentions, a poll and a card survive local projections");
            check(group.apply(true).seenBy == null, "an unsent message shows no readers");
            PersonPage known = PersonPage.parse(new String[]{"Ada",""}), gone = PersonPage.parse(new String[]{"Ada","1"});
            check(known.tagged(false,false).equals(java.util.Arrays.asList("Send message","View profile")),
                    "a name in a message offers a message and the profile");
            check(known.tagged(true,true).equals(java.util.Collections.singletonList("View profile"))
                    && gone.tagged(true,false).equals(java.util.Collections.singletonList("View profile")),
                    "one's own name and a blocked person's offer the profile alone");
        } finally { senderForNext=null; featuresForNext=null; }
    }

    /** Server history behind a signed-in list: records what was asked and answers what the test sets. */
    private static final class OlderFeatures implements NativeInboxView.Features {
        final ArrayDeque<String> asked = new ArrayDeque<>();
        long answer = NativeHistory.LOADING;
        public void avatar(TextView view, String thread) {}
        public void openMedia(NativeInbox.Message row) {}
        public void pick(String thread, NativeSendBar bar) {}
        public int accent(String thread) { return Palette.LIGHT.outgoing; }
        public void details(String thread, Runnable refresh, Runnable search) {}
        public void dispose() {}
        public long askOlder(String thread, long shownMs) {
            asked.add(thread + "|" + (shownMs == Long.MAX_VALUE ? "look" : "" + shownMs));
            return answer;
        }
        public long olderState(String thread) { return answer; }
        public long askSealed(String thread, long shownMs) {
            asked.add("sealed " + thread + "|" + (shownMs == Long.MAX_VALUE ? "look" : "" + shownMs));
            return answer;
        }
        public long sealedState(String thread) { return answer; }
        void expect(String... calls) {
            check(Arrays.asList(calls).equals(new java.util.ArrayList<>(asked)), "asked " + asked);
            asked.clear();
        }
    }

    private static NativeInbox.Message[] sequence(String thread, int newest, int count) {
        NativeInbox.Message[] rows = new NativeInbox.Message[count];
        for (int i = 0; i < count; i++) {
            rows[i] = new NativeInbox.Message("m" + (newest - i), thread, "peer", "sample", newest - i);
        }
        return rows;
    }

    private static void scroll(Inbox h, int position, int top) {
        h.rows.setSelectionFromTop(position, top);
        h.drain();
        h.rows.runPosted();
        h.drain();
    }

    private static Inbox signedIn(OlderFeatures server) {
        senderForNext = new ScriptedSender();
        featuresForNext = server;
        try { return new Inbox(); } finally { senderForNext = null; featuresForNext = null; }
    }

    private static void messageActions() {
        ScriptedSender session = new ScriptedSender();
        ArrayDeque<String> copied = new ArrayDeque<>(), forwarded = new ArrayDeque<>();
        ArrayDeque<java.util.function.IntConsumer> scopes = new ArrayDeque<>();
        ArrayDeque<String> removed = new ArrayDeque<>();
        boolean[] support = {false};
        boolean[] link = {false};
        senderForNext = session;
        featuresForNext = new NativeInboxView.Features() {
            public void avatar(TextView view, String thread) {}
            public void openMedia(NativeInbox.Message row) { copied.add("opened"); }
            public void pick(String thread, NativeSendBar bar) {}
            public int accent(String thread) { return Palette.LIGHT.outgoing; }
            public void details(String thread, Runnable refresh, Runnable search) {}
            public void dispose() {}
            public CharSequence links(String text) { return "~" + text; }
            public boolean openLink(TextView message, float x, float y) { return link[0]; }
            public void copy(String text) { copied.add(text); }
            public void shareText(String text) { copied.add("shared " + text); }
            public boolean canForward(NativeInbox.Message row) { return !"fixed".equals(row.id); }
            public void forward(NativeInbox.Message row) { forwarded.add(row.id); }
            public boolean supportsRemoval() { return support[0]; }
            public void removalKind(String thread, java.util.function.IntConsumer ready) { scopes.add(ready); }
            public void removeMessage(NativeInbox.Message row, boolean deviceOnly) { removed.add(row.id + "|" + deviceOnly); }
        };
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            featuresForNext = null;
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            NativeInbox.Message mine = new NativeInbox.Message("own-mid", SECOND.threadId, "local-owner", "my text", 5);
            NativeInbox.Message gone = new NativeInbox.Message("gone", SECOND.threadId, "peer", "", 4, null,
                    NativeInbox.Activity.EMPTY, null, false, -1, null, false, NativeInbox.KIND_TEXT, false, true, null, null);
            NativeInbox.Message voice = new NativeInbox.Message("fixed", SECOND.threadId, "peer", "", 3, null,
                    NativeInbox.Activity.EMPTY, null, false, -1, null, false, NativeInbox.KIND_VOICE, false, false, null, null);
            h.complete(SECOND.threadId, null, page(null, mine, gone, voice));
            LinearLayout options = (LinearLayout) part(h.rootView, 8);

            // A tap opens a link, or shows when the message was sent.
            LinearLayout row = h.row(2, null);
            TextView body = (TextView) row.getChildAt(4);
            check("~my text".contentEquals(body.getText()), "addresses are marked");
            link[0] = true;
            body.performClick();
            h.row(2, row);
            check(row.getChildAt(0).getVisibility() == View.GONE, "a link does not toggle the time");
            link[0] = false;
            body.performClick();
            h.row(2, row);
            check(row.getChildAt(0).getVisibility() == View.VISIBLE && seenLine(row).getVisibility() == View.VISIBLE
                    && "Sent".contentEquals(seenLine(row).getText()), "time and state");
            check(options.getVisibility() == View.GONE, "a tap opens no actions");
            body.performClick();
            h.row(2, row);
            check(row.getChildAt(0).getVisibility() == View.GONE, "a second tap hides them");

            // Copying and forwarding need no sendable chat. An unsent message has no actions.
            ((TextView) h.row(1, null).getChildAt(4)).performLongClick();
            check(h.overlay() == null, "nothing to do with an unsent message");
            ((TextView) h.row(0, null).getChildAt(4)).performLongClick();
            check(h.overlay() == null, "nothing opens for a voice note without a copy");
            body.performLongClick();
            check(h.overlay() != null && options.getVisibility() == View.GONE, "actions before the route is known");
            check(h.pill().getVisibility() == View.GONE, "no reactions before the route is known");
            check("Copy,Forward,More".equals(labels(h.bar())), "bar: " + labels(h.bar()));
            TextView copy = h.button("Copy");
            h.tap("Copy");
            check(h.overlay() == null && "my text".equals(copied.poll()) && copied.isEmpty(), "copied once");
            copy.performClick();
            check(copied.isEmpty(), "a closed overlay does nothing");
            body.performLongClick();
            check(h.sheet() == null, "More starts closed");
            h.tap("More");
            check("Share".equals(labels(h.sheet())) && "Copy,Forward,More".equals(labels(h.bar())), "Share is under More");
            h.tap("Share");
            check("shared my text".equals(copied.poll()) && copied.isEmpty() && h.overlay() == null, "shared once");
            body.performLongClick();
            h.tap("Forward");
            check("own-mid".equals(forwarded.poll()) && h.overlay() == null, "forwarded");
            support[0] = true;
            ((TextView) h.row(0, null).getChildAt(4)).performLongClick();
            check("More".equals(labels(h.bar())) && !h.button("More").isEnabled(),
                    "More waits to learn what the chat can forget");
            scopes.remove().accept(2);
            check(h.button("More").isEnabled(), "and then opens");
            h.tap("More");
            TextView forget = h.button("Remove from this device");
            check(forget != null && h.button("Remove for you") == null, "received voice with sending off");
            forget.performClick();
            forget.performClick();
            check("fixed|true".equals(removed.poll()) && removed.isEmpty() && h.overlay() == null,
                    "one device-only question, never an unsend");
            body.performLongClick();
            h.view.back();
            body.performLongClick();
            scopes.remove().accept(2);
            h.tap("More");
            check("Share".equals(labels(h.sheet())), "a closed overlay ignores its late removal scope");
            scopes.remove().accept(1);
            check("Share,Pin,Remove for you".equals(labels(h.sheet())), "More stays open and gains the account option: "
                    + labels(h.sheet()));
            h.tap("Remove for you");
            check("own-mid|false".equals(removed.poll()) && session.sent.isEmpty(), "opens the account question");

            // The overlay closes when the chat becomes sendable, because its actions change.
            body.performLongClick();
            session.checks.remove(0).accept(Kind.ENCRYPTED);
            h.view.refreshSend();
            scopes.remove().accept(1);
            check(h.overlay() == null, "stale actions go away");
            body.performLongClick();
            check("Reply,Copy,Forward,Edit,Unsend,More".equals(labels(h.bar())), "own text: " + labels(h.bar()));
            h.tap("Unsend");
            scopes.remove().accept(2);
            check(h.button("Remove from this device") == null && h.button("More") == null
                    && h.pill().getVisibility() == View.GONE, "a late choice cannot appear beside confirm unsend");
            check(h.button("Unsend for everyone") != null && h.button("Cancel") != null && h.button("Copy") == null
                    && session.sent.isEmpty(), "only the question is left");
            h.tap("Cancel");
            check(h.overlay() == null && session.sent.isEmpty(), "cancelled, and nothing left");
        }
    }

    private static NativeInbox.Message carded(String id, String sender, String body, long at, LinkCard card) {
        NativeInbox.Message message = new NativeInbox.Message(id, SECOND.threadId, sender, body, at);
        message.card = card;
        return message;
    }

    private static void linkCards() {
        ScriptedSender session = new ScriptedSender();
        ArrayDeque<String> copied = new ArrayDeque<>(), opened = new ArrayDeque<>(), pictured = new ArrayDeque<>();
        senderForNext = session;
        featuresForNext = new NativeInboxView.Features() {
            public void avatar(TextView view, String thread) {}
            public void openMedia(NativeInbox.Message row) {}
            public void pick(String thread, NativeSendBar bar) {}
            public int accent(String thread) { return Palette.LIGHT.outgoing; }
            public void details(String thread, Runnable refresh, Runnable search) {}
            public void dispose() {}
            public void copy(String text) { copied.add(text); }
            public void shareText(String text) { copied.add("shared " + text); }
            public boolean canForward(NativeInbox.Message row) { return true; }
            public void open(String url) { opened.add(url); }
            public void cardPicture(android.widget.ImageView view, NativeInbox.Message row) {
                if (row.card != null && !row.unsent) pictured.add(row.id);
            }
        };
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            featuresForNext = null;
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            LinkCard post = new LinkCard("Story", "About", "https://example.org/story", "example.org", true, 3, true);
            LinkCard link = new LinkCard("", "", "https://example.org/b", "example.org", false, 1, false);
            NativeInbox.Message only = carded("only", "peer", "", 3, post);
            NativeInbox.Message texted = carded("texted", "peer", "see example.org/b", 4, link);
            NativeInbox.Message mine = carded("mine", "local-owner", "", 5, post);
            NativeInbox.Message gone = new NativeInbox.Message("gone", SECOND.threadId, "peer", "", 2, null,
                    NativeInbox.Activity.EMPTY, null, false, -1, null, false, NativeInbox.KIND_TEXT, false, true, null, null);
            gone.card = post;
            NativeInbox.Message plain = new NativeInbox.Message("plain", SECOND.threadId, "peer", "words", 1);
            h.complete(SECOND.threadId, null, page(null, mine, texted, only, gone, plain));
            LinearLayout options = (LinearLayout) part(h.rootView, 8);

            LinearLayout row = h.row(2, null);
            TextView body = (TextView) row.getChildAt(4);
            LinearLayout card = (LinearLayout) row.getChildAt(5);
            check(body.getVisibility() == View.GONE && card.getVisibility() == View.VISIBLE, "a card without text has no bubble");
            check("Story".contentEquals(((TextView) card.getChildAt(1)).getText())
                    && "About".contentEquals(((TextView) card.getChildAt(2)).getText())
                    && "example.org".contentEquals(((TextView) card.getChildAt(3)).getText())
                    && "+2".contentEquals(((TextView) card.getChildAt(4)).getText()), "title, subtitle, host and how many more");
            check(card.getContentDescription().toString().endsWith(
                    "Shared post. Story. About. example.org. 2 more. Tap to open"), "read as one thing");
            check(pictured.contains("only") && opened.isEmpty(), "shown, and nothing opened by itself");
            card.performClick();
            check("https://example.org/story".equals(opened.poll()) && opened.isEmpty(), "a tap opens the address");
            card.performLongClick();
            check(h.overlay() != null && options.getVisibility() == View.GONE, "actions on a card");
            check("Forward,More".equals(labels(h.bar())), "no text to copy: " + labels(h.bar()));
            h.tap("More");
            check("Share,Copy link".equals(labels(h.sheet())), "a card under More: " + labels(h.sheet()));
            h.tap("Share");
            check("shared https://example.org/story".equals(copied.poll()), "a card is shared as its link");
            card.performLongClick();
            h.tap("More");
            h.tap("Copy link");
            check("https://example.org/story".equals(copied.poll()) && h.overlay() == null, "link copied");

            LinearLayout second = h.row(3, null);
            TextView words = (TextView) second.getChildAt(4);
            LinearLayout under = (LinearLayout) second.getChildAt(5);
            check(words.getVisibility() == View.VISIBLE && under.getVisibility() == View.VISIBLE
                    && "Link".contentEquals(((TextView) under.getChildAt(1)).getText())
                    && under.getChildAt(2).getVisibility() == View.GONE
                    && under.getChildAt(4).getVisibility() == View.GONE, "text stays above its card");
            words.performLongClick();
            check("Copy,Forward,More".equals(labels(h.bar())), "copy and forward: " + labels(h.bar()));
            h.tap("More");
            check("Share,Copy link".equals(labels(h.sheet())), "share and the link: " + labels(h.sheet()));
            h.tap("Share");
            check("shared see example.org/b".equals(copied.poll()), "the link is not repeated");

            LinearLayout unsent = h.row(1, null);
            for (int i = 0; i < unsent.getChildCount(); i++)
                check(!(unsent.getChildAt(i) instanceof LinkCardView), "an unsent message has no card");
            // A recycled row lets its card go.
            LinearLayout reused = h.row(0, row);
            check(reused == row && card.getVisibility() == View.GONE && body.getVisibility() == View.VISIBLE,
                    "a plain message in a card's row");
            card.performClick();
            check(opened.isEmpty(), "the old address is not opened");

            session.checks.remove(0).accept(Kind.PLAIN);
            h.view.refreshSend();
            ((LinearLayout) h.row(4, null).getChildAt(5)).performLongClick();
            check("Reply,Forward,Unsend,More".equals(labels(h.bar())), "no text to edit: " + labels(h.bar()));
            h.tap("More");
            check("Share,Copy link".equals(labels(h.sheet())), "share and copy link: " + labels(h.sheet()));
        } finally { senderForNext = null; featuresForNext = null; }
    }

    private static void olderMessagesLoadWhileScrolling() {
        OlderFeatures server = new OlderFeatures();
        String chat = SECOND.threadId;
        try (Inbox h = signedIn(server)) {
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            h.complete(chat, null, page(HISTORY, sequence(chat, 100, 40)));
            // At the newest message only the position of a hole is looked up.
            scroll(h, 39, 0);
            server.expect(chat + "|look");
            check(h.worker.isEmpty() && h.status.getVisibility() == View.GONE, "nothing loads far from the end");
            server.answer = 20 << 3 | NativeHistory.STORED;
            h.view.refreshOlder(false);
            scroll(h, 13, -5);
            check(h.worker.isEmpty(), "still far enough from the end");
            scroll(h, 12, -5);
            action(h.more, false);
            check(h.status.getVisibility() == View.GONE, "a page from the device loads silently");
            h.complete(chat, HISTORY, page(null, sequence(chat, 60, 30)));
            h.anchor(42, -5);
            check("m73".equals(((NativeInbox.Message) h.adapter.getItem(42)).id), "the same message stays put");
            server.expect();

            // The stored stretch continues to 31. Its end is near only within a dozen rows.
            server.answer = 31 << 3 | NativeHistory.LOADING;
            scroll(h, 0, 0);
            server.expect(chat + "|0");
            h.notice("Loading older messages…");
            scroll(h, 1, 0);
            server.expect();
            check(h.worker.isEmpty(), "one request at a time");

            // The answer is read down to more rows than are shown, in as few reads as possible.
            server.answer = 11 << 3 | NativeHistory.LOADED;
            h.view.refreshOlder(false);
            h.rows.runPosted();
            h.drain();
            check(h.worker.size() == 1, "the answer is read once");
            h.drain();
            h.pages(chat, page("deep", sequence(chat, 101, 71)), page(null, sequence(chat, 30, 20)));
            check(h.adapter.getCount() == 91 && h.requestedLimit == 100, "both pages replace the list");
            check("m32".equals(((NativeInbox.Message) h.adapter.getItem(h.rows.getFirstVisiblePosition())).id),
                    "a message that arrived meanwhile does not move the reader");
            server.expect();

            // Nothing older: the list ends without a word and asks no more.
            server.answer = NativeHistory.COMPLETE;
            scroll(h, 0, 0);
            server.expect(chat + "|0");
            scroll(h, 1, 0);
            scroll(h, 0, 0);
            server.expect();
            check(h.status.getVisibility() == View.GONE && h.worker.isEmpty(), "the first message is reached");
            action(h.retry, false);
            h.view.refreshOlder(true);
            scroll(h, 0, 0);
            server.expect(chat + "|0");
        }
    }

    private static void restoredMessagesLoadInAnEncryptedChat() {
        OlderFeatures server = new OlderFeatures();
        NativeInbox.Message chat = new NativeInbox.Message("s1", "sealed", "peer", "sample", 100,
                null, NativeInbox.Activity.EMPTY, "Synthetic chat", true, 0);
        try (Inbox h = signedIn(server)) {
            h.complete(null, null, page(null, chat, FIRST));
            h.row(0, null).performClick();
            h.drain();
            // Not joined: nothing older can come, and it is not asked again.
            server.answer = NativeHistory.UNAVAILABLE;
            h.complete("sealed", null, page(null, sequence("sealed", 100, 40)));
            scroll(h, 0, 0);
            check(!server.asked.isEmpty() && server.asked.stream().allMatch(call -> call.startsWith("sealed ")),
                    "an encrypted chat is never asked for on the plain way: " + server.asked);
            server.asked.clear();
            scroll(h, 1, 0);
            scroll(h, 0, 0);
            server.expect();
            check(h.status.getVisibility() == View.GONE, "and says nothing");

            // The phone joins while the chat is open.
            server.answer = NativeHistory.STORED;
            h.view.refreshOlder(false);
            server.answer = NativeHistory.LOADING;
            scroll(h, 0, 0);
            server.expect("sealed sealed|0");
            h.notice("Loading older messages\u2026");
            server.answer = NativeHistory.LOADED;
            h.view.refreshOlder(false);
            h.rows.runPosted();
            h.drain();
            h.complete("sealed", null, page(null, sequence("sealed", 100, 60)));
            check(h.adapter.getCount() >= 60, "restored messages join the list");
            server.asked.clear();
            server.answer = NativeHistory.FAILED;
            scroll(h, 0, 0);
            action(h.retry, true);
            server.asked.clear();
            server.answer = NativeHistory.LOADING;
            h.retry.performClick();
            server.expect("sealed sealed|0");
        } finally { senderForNext = null; featuresForNext = null; }
    }

    private static void holesFillBeforeTheyAreReached() {
        OlderFeatures server = new OlderFeatures();
        String chat = SECOND.threadId;
        try (Inbox h = signedIn(server)) {
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            h.complete(chat, null, page(HISTORY, sequence(chat, 100, 60)));
            server.answer = 80L << 3 | NativeHistory.STORED;
            scroll(h, 59, 0);
            server.expect(chat + "|look");
            // Rows are oldest first from 41, so 81 is row 40 and a dozen rows ahead is row 52.
            scroll(h, 52, 0);
            server.expect();
            server.answer = 80L << 3 | NativeHistory.FAILED;
            scroll(h, 51, 0);
            server.expect(chat + "|0");
            check("Couldn’t load older messages · Retry".contentEquals(h.retry.getText()), "a refusal is shown");
            action(h.retry, true);
            scroll(h, 51, 0);
            server.expect();
            h.retry.performClick();
            server.expect(chat + "|0");
            // Away from the hole the refusal is forgotten, and coming back asks again.
            scroll(h, 59, 0);
            action(h.retry, false);
            server.answer = 80L << 3 | NativeHistory.LOADING;
            scroll(h, 51, 0);
            server.expect(chat + "|0");
            action(h.retry, false);
            check(h.status.getVisibility() == View.GONE, "a hole ahead loads silently");
        }
    }

    private static void newMessagesKeepTheReadersPlace() {
        OlderFeatures server = new OlderFeatures();
        server.answer = NativeHistory.COMPLETE;
        String chat = SECOND.threadId;
        try (Inbox h = signedIn(server)) {
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            h.complete(chat, null, page(HISTORY, sequence(chat, 100, 50)));
            scroll(h, 5, 0);
            h.complete(chat, HISTORY, page(null, sequence(chat, 50, 50)));
            scroll(h, 50, -9);
            insert();
            h.drain();
            action(h.retry, false);
            check(h.status.getVisibility() == View.GONE, "an automatic read says nothing");
            h.complete(chat, null, page(null, sequence(chat, 101, 101)));
            check(h.requestedLimit == 100 && h.adapter.getCount() == 101, "as deep as before");
            h.anchor(50, -9);

            // An open overlay reads on. A change that leaves its message alone leaves it open.
            ((ScriptedSender) h.sender).checks.remove(0).accept(Kind.ENCRYPTED);
            ((TextView) h.row(50, null).getChildAt(4)).performLongClick();
            check(h.overlay() != null, "overlay open");
            insert();
            h.drain();
            h.complete(chat, null, page(null, sequence(chat, 101, 101)));
            check(h.overlay() != null, "the same rows again: still open");
            // A new message closes it.
            insert();
            h.drain();
            h.complete(chat, null, page(null, sequence(chat, 102, 102)));
            check(h.overlay() == null, "a new message closes it");

            // A read that ends after the reader left the newest message keeps their place too.
            h.rows.setSelectionFromTop(101, 0);
            h.drain();
            insert();
            h.drain();
            h.queueResult(chat, null, page("newest", sequence(chat, 103, 50)));
            h.rows.setSelectionFromTop(60, -3);
            h.drain();
            h.complete(chat, null, page(null, sequence(chat, 103, 103)));
            h.anchor(60, -3);

            // At the newest message the list follows, and drops the pages above the screen.
            h.rows.setSelectionFromTop(102, 0);
            h.drain();
            insert();
            h.drain();
            h.complete(chat, null, page("newest", sequence(chat, 104, 50)));
            check(h.adapter.getCount() == 50 && h.rows.getFirstVisiblePosition() == 49, "the newest message shows");

            // A failed read leaves the rows and offers one way on.
            scroll(h, 30, 0);
            insert();
            h.drain();
            h.complete(chat, null, NativeInbox.Page.failure(NativeInbox.Error.BUSY));
            check(h.adapter.getCount() == 50 && "Retry".contentEquals(h.retry.getText()), "the rows stay");
            action(h.retry, true);
        }
    }

    private static void olderChatsLoadWhileScrolling() {
        OlderFeatures server = new OlderFeatures();
        NativeInbox.Message[] chats = new NativeInbox.Message[30];
        for (int i = 0; i < chats.length; i++) {
            chats[i] = new NativeInbox.Message("head" + i, "chat" + i, "peer", "sample", 100 - i);
        }
        try (Inbox h = signedIn(server)) {
            h.complete(null, null, page(THREADS, Arrays.copyOf(chats, 20)));
            scroll(h, 6, 0);
            check(h.worker.isEmpty(), "the end is not near");
            scroll(h, 7, 0);
            h.complete(null, THREADS, page(null, Arrays.copyOfRange(chats, 20, 30)));
            h.anchor(7, 0);
            scroll(h, 16, 0);
            server.expect();
            scroll(h, 17, -4);
            server.expect("null|0");
            check(h.status.getVisibility() == View.GONE, "no notice before the end is on screen");
            scroll(h, 29, 0);
            h.notice("Loading older chats…");
            scroll(h, 17, -4);

            // A chat that moves to the top moves the others down by one, not the reader.
            NativeInbox.Message[] next = new NativeInbox.Message[31];
            next[0] = new NativeInbox.Message("fresh", "chat25", "peer", "sample", 200);
            for (int i = 0, at = 1; i < 30; i++) if (i != 25) next[at++] = chats[i];
            next[30] = new NativeInbox.Message("older", "chat30", "peer", "sample", 1);
            server.answer = NativeHistory.LOADED;
            h.view.refreshOlder(false);
            h.rows.runPosted();
            h.drain();
            h.complete(null, null, page(null, next));
            h.anchor(18, -4);
            check("chat17".equals(((NativeInbox.Message) h.adapter.getItem(18)).threadId), "the same chat stays put");
            server.expect();

            server.answer = NativeHistory.FAILED;
            scroll(h, 30, 0);
            server.expect("null|0");
            check("Couldn’t load older chats · Retry".contentEquals(h.retry.getText()), "the list says so too");
            action(h.retry, true);
            // A search covers this device only.
            h.search.setText("ch");
            h.complete(null, null, page(null, chats[1]));
            action(h.retry, false);
            scroll(h, 0, 0);
            server.expect();
        }
        // The unread list holds what is saved: reaching its end asks Messenger for nothing.
        try (Inbox h = signedIn(server)) {
            h.complete(null, null, page(null, Arrays.copyOf(chats, 20)));
            server.asked.clear();
            h.view.showList(NativeInboxController.ThreadList.UNREAD);
            h.drain();
            h.complete(null, null, page(null, Arrays.copyOf(chats, 20)));
            scroll(h, 19, 0);
            h.rows.runPosted();
            server.expect();
        }
    }

    private static void newMessageButton() {
        ArrayDeque<java.util.function.Consumer<String>> asked = new ArrayDeque<>();
        featuresForNext = new NativeInboxView.Features() {
            public void avatar(TextView view, String thread) {}
            public void openMedia(NativeInbox.Message row) {}
            public void pick(String thread, NativeSendBar bar) {}
            public int accent(String thread) { return Palette.LIGHT.outgoing; }
            public void details(String thread, Runnable refresh, Runnable search) {}
            public void dispose() {}
            public boolean canCompose() { return true; }
            public void compose(java.util.function.Consumer<String> open) { asked.add(open); }
        };
        try (Inbox h = new Inbox()) {
            featuresForNext = null;
            h.complete(null, null, page(null, SECOND, FIRST));
            LinearLayout header = (LinearLayout) ((LinearLayout) part(h.rootView, 0)).getChildAt(0);
            TextView compose = (TextView) header.getChildAt(header.getChildCount() - 1);
            check("New message".contentEquals(compose.getContentDescription()), "compose has a description");
            action(compose, true);
            compose.performClick();
            check(asked.size() == 1, "compose asks for a person");
            asked.peek().accept(SECOND.threadId);
            h.drain();
            check(SECOND.threadId.equals(h.controller.state().selectedThreadId), "the picked chat opens");
            h.complete(SECOND.threadId, null, page(null, SECOND));
            action(compose, false);
            h.back.performClick();
            h.drain();
            action(compose, true);
        } finally { featuresForNext = null; }
    }

    /** What a held chat was offered: where its choices go and what a confirmed one runs. */
    private static final class HeldAsked {
        final String thread;
        final LinearLayout column;
        final Runnable refresh;
        HeldAsked(String thread, LinearLayout column, Runnable refresh) {
            this.thread = thread;
            this.column = column;
            this.refresh = refresh;
        }
    }

    private static void heldChatOffersItsChoices() {
        ArrayList<HeldAsked> offers = new ArrayList<>();
        java.util.HashSet<String> removed = new java.util.HashSet<>();
        ScriptedSender session = new ScriptedSender();
        senderForNext = session;
        featuresForNext = signedInFeatures(offers, removed);
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page("more-chats", SECOND, FIRST));
            h.view.showList(NativeInboxController.ThreadList.REQUESTS);
            h.drain();
            h.complete(null, null, page("more-requests", FIRST, SECOND));
            h.row(1, null).performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            check(offers.isEmpty(), "nothing is offered before the chat is known to be held");
            session.checks.remove(0).accept(Kind.REQUEST);
            check(offers.size() == 1 && SECOND.threadId.equals(offers.get(0).thread), "a request gets its choices");
            LinearLayout column = offers.get(0).column;
            LinearLayout slot = (LinearLayout) h.rootView.getChildAt(h.rootView.getChildCount() - 1);
            check(slot.getChildCount() == 1 && slot.getChildAt(0) == column, "under the reason");
            h.view.refreshSend();
            check(offers.size() == 1, "not rebuilt while nothing changed");

            // Blocking leaves it a request; the confirmed change reads the chat again.
            offers.get(0).refresh.run();
            check(offers.size() == 2 && offers.get(1).column != column, "read again after a change");
            check(slot.getChildCount() == 1 && slot.getChildAt(0) == offers.get(1).column,
                    "the old choices are replaced");

            // Accepted: the composer returns and the choices go.
            session.routeChanges.put(SECOND.threadId, 1L);
            h.view.refreshSend();
            session.checks.remove(0).accept(Kind.PLAIN);
            check(slot.getChildCount() == 0 && offers.size() == 2, "no choices beside a composer");

            // A blocked chat in Chats says why, and has its own slot for the way back.
            session.routeChanges.put(SECOND.threadId, 2L);
            h.view.refreshSend();
            session.checks.remove(0).accept(Kind.BLOCKED);
            TextView reason = (TextView) h.rootView.getChildAt(h.rootView.getChildCount() - 2);
            check(offers.size() == 3 && slot.getChildCount() == 1 && reason.getVisibility() == View.VISIBLE
                    && "You blocked this person. Unblock to reply.".contentEquals(reason.getText()), "blocked");

            session.routeChanges.put(SECOND.threadId, 3L);
            h.view.refreshSend();
            session.checks.remove(0).accept(Kind.SPAM);
            check(offers.size() == 4 && slot.getChildCount() == 1, "spam gets its choices");

            // Deleted: the chat is left for the list it came from.
            removed.add(SECOND.threadId);
            offers.get(3).refresh.run();
            h.drain();
            check("Message requests".contentEquals(h.title.getText()), "a deleted chat closes");
            check(reason.getVisibility() == View.GONE && slot.getChildCount() == 0 && offers.size() == 4,
                    "with its choices");
        }
    }

    private static NativeInboxView.Features signedInFeatures() {
        return signedInFeatures(new ArrayList<>(), new java.util.HashSet<>());
    }

    private static final ArrayList<HeldAsked> optioned = new ArrayList<>(), detailed = new ArrayList<>();
    private static int settingsOpened;
    /** The find-in-conversation hook handed to the details screen and the list menu, newest last. */
    private static final ArrayList<Runnable> searches = new ArrayList<>();

    private static void holdingAChatOpensItsOptions() {
        java.util.HashSet<String> removed = new java.util.HashSet<>();
        senderForNext = new ScriptedSender();
        featuresForNext = signedInFeatures(new ArrayList<>(), removed);
        optioned.clear();
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null, SECOND, FIRST));
            check(h.row(0, null).performLongClick() && optioned.size() == 1
                    && SECOND.threadId.equals(optioned.get(0).thread), "the held chat's options");
            check(h.controller.state().screen == NativeInboxController.Screen.THREADS, "the chat stays closed");
            h.drain();
            optioned.get(0).refresh.run();
            check(h.worker.isEmpty(), "a changed setting only redraws the list");
            removed.add(SECOND.threadId);
            optioned.get(0).refresh.run();
            check(!h.worker.isEmpty(), "a deleted chat reads the list again");
        }
    }

    private static NativeInboxView.Features signedInFeatures(
            ArrayList<HeldAsked> offers, java.util.HashSet<String> removed) {
        return new NativeInboxView.Features() {
            public boolean removed(String thread) { return removed.contains(thread); }
            public void heldActions(String thread, LinearLayout column, Runnable refresh) {
                offers.add(new HeldAsked(thread, column, refresh));
            }
            public void avatar(TextView view, String thread) {}
            public void openMedia(NativeInbox.Message row) {}
            public void pick(String thread, NativeSendBar bar) {}
            public int accent(String thread) { return Palette.LIGHT.outgoing; }
            public void details(String thread, Runnable refresh, Runnable search) {
                detailed.add(new HeldAsked(thread, null, refresh));
                searches.add(search);
            }
            public void listMenu(String thread, boolean unread, Runnable refresh, Runnable search) {
                optioned.add(new HeldAsked(thread, null, refresh));
                searches.add(search);
            }
            public void dispose() {}
            public boolean canCompose() { return true; }
            public boolean hasSettings() { return true; }
            public void openSettings() { settingsOpened++; }
        };
    }

    private static TextView headerAction(Inbox h, String description) {
        LinearLayout header = (LinearLayout) ((LinearLayout) part(h.rootView, 0)).getChildAt(0);
        for (int i = 0; i < header.getChildCount(); i++) {
            View child = header.getChildAt(i);
            if (child instanceof TextView && child.getContentDescription() != null
                    && description.contentEquals(child.getContentDescription())) return (TextView) child;
        }
        return null;
    }

    private static final String SETTINGS = "Settings";

    private static LinearLayout bar(Inbox h) {
        return (LinearLayout) h.screenView.getChildAt(h.screenView.getChildCount() - 1);
    }

    private static LinearLayout tab(Inbox h, int at) {
        return (LinearLayout) ((LinearLayout) bar(h).getChildAt(1)).getChildAt(at);
    }

    private static TextView badge(Inbox h, int at) {
        return (TextView) ((FrameLayout) tab(h, at).getChildAt(0)).getChildAt(1);
    }

    /** The Menu page, or null before it was first chosen. */
    private static LinearLayout menuPage(Inbox h) {
        return h.screenView.getChildCount() < 3 ? null : (LinearLayout) h.screenView.getChildAt(1);
    }

    private static LinearLayout menuContent(Inbox h) {
        return (LinearLayout) ((ViewGroup) menuPage(h).getChildAt(1)).getChildAt(0);
    }

    private static LinearLayout menuRow(Inbox h, String title) {
        LinearLayout content = menuContent(h);
        for (int i = 0; i < content.getChildCount(); i++) {
            if (!(content.getChildAt(i) instanceof LinearLayout) || content.getChildAt(i) instanceof AccountCarousel) continue;
            LinearLayout row = (LinearLayout) content.getChildAt(i);
            if (title.contentEquals(((TextView) ((LinearLayout) row.getChildAt(1)).getChildAt(0)).getText())) return row;
        }
        return null;
    }

    private static boolean onMenu(Inbox h) {
        LinearLayout menu = menuPage(h);
        boolean shown = menu != null && menu.getVisibility() == View.VISIBLE;
        check(h.rootView.getVisibility() == (shown ? View.GONE : View.VISIBLE), "one page at a time");
        check(tab(h, 0).isSelected() != tab(h, 1).isSelected(), "one tab is chosen");
        return shown;
    }

    private static NativeInbox.Message chat(String thread, int unread) {
        return new NativeInbox.Message(thread, thread, "sender:1", "text", 20, null,
                NativeInbox.Activity.EMPTY, "Sample " + thread, false, unread);
    }

    /** The bar and the Menu page: what shows when, the numbers, Back and what survives a new view. */
    private static void tabsAndMenu() {
        ArrayList<java.util.function.IntConsumer> asked = new ArrayList<>();
        ScriptedSender session = new ScriptedSender();
        NativeInbox.Message marked = chat("c", 0);
        marked.marked = true;
        NativeInbox.Message[] chats = {chat("a", 2), chat("b", 1), marked, chat("d", 0), chat("e", -1)};
        NativeInboxController.SavedState saved;
        android.view.View.posted.clear();
        senderForNext = session;
        featuresForNext = tabbedFeatures(asked);
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null, chats));
            check(!onMenu(h) && menuPage(h) == null, "Chats first, and no Menu page is built for it");
            check(bar(h).getVisibility() == View.VISIBLE, "the bar is under the list");
            check(tab(h, 0).getMinimumHeight() >= 48 && tab(h, 1).getMinimumHeight() >= 48, "tall enough to touch");
            check("Chats, tab 1 of 2, 3 unread chats".contentEquals(tab(h, 0).getContentDescription()),
                    "said with its count: " + tab(h, 0).getContentDescription());
            check("3".contentEquals(badge(h, 0).getText()) && badge(h, 0).getVisibility() == View.VISIBLE, "count");
            check("Menu, tab 2 of 2".contentEquals(tab(h, 1).getContentDescription())
                    && badge(h, 1).getVisibility() == View.GONE, "no number before the requests are read");
            check(asked.isEmpty(), "requests are not read before the first frame");
            android.view.View.runPostedForTest();
            check(asked.size() == 1, "they are read once");
            asked.get(0).accept(2);
            check("2".contentEquals(badge(h, 1).getText())
                    && "Menu, tab 2 of 2, 2 message requests".contentEquals(tab(h, 1).getContentDescription()),
                    "requests waiting");
            // A redraw of the same rows reads nothing.
            h.view.refreshTimes();
            h.view.refreshAppearance();
            h.view.showChats();
            h.drain();
            android.view.View.runPostedForTest();
            check(asked.size() == 1, "no read on a redraw");

            // Tapping Chats on Chats goes to the top.
            h.rows.setSelectionFromTop(3, -4);
            h.drain();
            tab(h, 0).performClick();
            h.drain();
            h.anchor(0, 0);
            h.rows.setSelectionFromTop(2, -9);
            h.drain();

            tab(h, 1).performClick();
            check(onMenu(h) && tab(h, 1).isSelected() && bar(h).getVisibility() == View.VISIBLE, "on Menu");
            check(menuRow(h, "Message requests") != null && menuRow(h, "Archive") != null
                    && menuRow(h, "Spam") != null && menuRow(h, SETTINGS) != null, "its four rows");
            check("Sample Person".contentEquals(((TextView) menuContent(h).getChildAt(1)).getText()),
                    "under the account's name");
            h.view.back();
            check(!onMenu(h) && h.exits == 0, "Back on Menu goes to Chats");
            h.anchor(2, -9);

            tab(h, 1).performClick();
            menuRow(h, "Spam").performClick();
            h.drain();
            h.complete(null, null, page(null, FIRST));
            check(h.requestedList == NativeInboxController.ThreadList.SPAM && !onMenu(h)
                    && bar(h).getVisibility() == View.GONE, "the list covers Menu and has no bar");
            h.row(0, null).performClick();
            h.drain();
            check(bar(h).getVisibility() == View.GONE, "none inside a chat");
            h.complete(FIRST.threadId, null, page(HISTORY, FIRST));
            h.view.back();
            h.drain();
            if (!h.worker.isEmpty()) h.complete(null, null, page(null, FIRST));
            h.view.back();
            h.drain();
            if (!h.worker.isEmpty()) h.complete(null, null, page(null, chats));
            check(onMenu(h) && h.exits == 0, "Back from the list is Menu again");
            saved = h.view.saveState();
        }
        senderForNext = session;
        featuresForNext = tabbedFeatures(asked);
        try (Inbox h = new Inbox(saved)) {
            check(onMenu(h) && menuRow(h, "Spam") != null, "a new view comes back on Menu");
            h.view.back();
            check(!onMenu(h) && h.exits == 0, "and Back still goes to Chats");
            h.view.back();
            check(h.exits == 1, "Back on Chats leaves");
        }

        // A search, its words and the keyboard take the bar away; a chat from outside is under Chats.
        senderForNext = session;
        featuresForNext = tabbedFeatures(asked);
        asked.clear();
        android.view.View.posted.clear();
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null, chats));
            h.controller.setQuery("sample");
            h.drain();
            check(bar(h).getVisibility() == View.GONE, "gone while the list is filtered");
            h.complete(null, null, page(null, chat("a", 2)));
            check("3".contentEquals(badge(h, 0).getText()), "a filtered list does not change the number");
            h.controller.setQuery("");
            h.drain();
            NativeInbox.Message[] many = new NativeInbox.Message[11];
            for (int i = 0; i < many.length; i++) many[i] = chat("t" + i, 1);
            h.complete(null, null, page(null, many));
            check(bar(h).getVisibility() == View.VISIBLE && "9+".contentEquals(badge(h, 0).getText())
                    && "Chats, tab 1 of 2, more than 9 unread chats".contentEquals(tab(h, 0).getContentDescription()),
                    "nine at the most");
            android.view.View.runPostedForTest();
            int reads = asked.size();
            check(reads >= 1, "read for the new rows");
            tab(h, 1).performClick();
            h.view.openAtNewest(FIRST.threadId);
            h.drain();
            h.complete(FIRST.threadId, null, page(HISTORY, FIRST));
            h.view.back();
            h.drain();
            if (!h.worker.isEmpty()) h.complete(null, null, page(null, chats));
            check(!onMenu(h) && h.exits == 0, "back from a chat asked for from outside is Chats");
            h.search.performClick();
            check(bar(h).getVisibility() == View.GONE, "gone while the search box is in use");
        } finally { senderForNext = null; featuresForNext = null; }
    }

    private static AccountCarousel.Host accountsForNext;

    /** Where accounts can be opened, their pictures stand at the top of Menu, and its rows stay as they are. */
    private static void accountsInMenu() {
        accountsForNext = (AccountCarousel.Host) java.lang.reflect.Proxy.newProxyInstance(
                AccountCarousel.Host.class.getClassLoader(), new Class<?>[] {AccountCarousel.Host.class}, (self, method, args) -> null);
        senderForNext = new ScriptedSender();
        featuresForNext = tabbedFeatures(new ArrayList<>());
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null, chat("a", 0)));
            tab(h, 1).performClick();
            check(menuContent(h).getChildAt(0) instanceof AccountCarousel, "the accounts are first");
            AccountCarousel top = (AccountCarousel) menuContent(h).getChildAt(0);
            check("7".equals(top.open) && "Sample Person".equals(top.own) && top.host == accountsForNext, "with the open one's name");
            check(menuRow(h, "Message requests") != null && menuRow(h, "Archive") != null
                    && menuRow(h, "Spam") != null && menuRow(h, SETTINGS) != null, "above the four rows");
        } finally {
            accountsForNext = null;
        }
    }

    private static NativeInboxView.Features tabbedFeatures(ArrayList<java.util.function.IntConsumer> asked) {
        NativeInboxView.Features base = signedInFeatures();
        return (NativeInboxView.Features) java.lang.reflect.Proxy.newProxyInstance(
                NativeInboxView.Features.class.getClassLoader(), new Class<?>[] {NativeInboxView.Features.class},
                (self, method, args) -> {
                    switch (method.getName()) {
                        case "requestsWaiting": asked.add((java.util.function.IntConsumer) args[0]); return null;
                        case "ownAccount": return "7";
                        case "ownName": {
                            @SuppressWarnings("unchecked")
                            java.util.function.Consumer<String> done = (java.util.function.Consumer<String>) args[0];
                            done.accept("Sample Person");
                            return null;
                        }
                        case "menuIcon": return new android.graphics.drawable.GradientDrawable();
                        case "accounts": return accountsForNext;
                        default:
                            try { return method.invoke(base, args); }
                            catch (java.lang.reflect.InvocationTargetException failed) { throw failed.getCause(); }
                    }
                });
    }

    private static void folderListsFromMenu() {
        ScriptedSender session = new ScriptedSender();
        senderForNext = session;
        featuresForNext = signedInFeatures();
        NativeInboxController.SavedState saved;
        NativeInbox.Message[] chats = {SECOND, FIRST, OLDER, OLDEST};
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page("more-chats", chats));
            h.rows.setSelectionFromTop(1, -12);
            h.drain();
            TextView compose = headerAction(h, "New message");

            // Each list has its own heading and empty text, and Back keeps the place in Chats.
            for (NativeInboxController.ThreadList list : new NativeInboxController.ThreadList[]{
                    NativeInboxController.ThreadList.REQUESTS, NativeInboxController.ThreadList.SPAM,
                    NativeInboxController.ThreadList.ARCHIVED}) {
                h.view.showList(list);
                h.drain();
                check(list.title.contentEquals(h.title.getText()), "heading " + list.title);
                check(h.search.getVisibility() == View.GONE && h.submit.getVisibility() == View.GONE,
                        "no search box in " + list.title);
                action(compose, false);
                check(bar(h).getVisibility() == View.GONE, "no tabs in " + list.title);
                action(h.messages, false);
                check("Back to Chats".contentEquals(h.back.getContentDescription()), "Back names where it goes");
                check(list.title.contentEquals(h.rows.getContentDescription()), "the list is named");
                // Neither search reaches a folder list.
                h.controller.setQuery("hidden filter");
                h.controller.showSearch();
                h.drain();
                h.complete(null, null, page(null));
                check(h.requestedList == list, "read the list picked");
                h.notice(list.empty);
                if (list == NativeInboxController.ThreadList.REQUESTS) h.view.back();
                else h.back.performClick();
                h.drain();
                check(h.exits == 0 && h.worker.isEmpty(), "Back returns to the cached Chats list");
                check("Pigeon".contentEquals(h.title.getText()) && h.search.getVisibility() == View.VISIBLE
                        && h.search.getText().length() == 0, "Chats is back as it was");
                check(h.adapter.getCount() == 4, "with its rows");
                android.widget.LinearLayout brand = (android.widget.LinearLayout) ((ViewGroup) h.title.getParent()).getChildAt(1);
                check(brand.getVisibility() == View.VISIBLE && h.title.getVisibility() == View.GONE,
                        "the mark and the drawn name stand for the title");
                android.animation.ValueAnimator.lastForTest = null;
                brand.getChildAt(0).performClick();
                android.animation.ValueAnimator flap = android.animation.ValueAnimator.lastForTest;
                check(flap != null, "a tap makes the bird flap");
                brand.getChildAt(0).performClick();
                check(flap == android.animation.ValueAnimator.lastForTest, "one flap at a time");
                flap.advanceForTest(1);
                brand.getChildAt(0).performClick();
                check(flap != android.animation.ValueAnimator.lastForTest, "and again once it is done");
                android.animation.ValueAnimator.lastForTest.advanceForTest(1);
                h.anchor(1, -12);
                action(compose, true);
                check(bar(h).getVisibility() == View.VISIBLE, "the tabs are back on Chats");
            }
            check("Message requests".equals(NativeInboxController.ThreadList.REQUESTS.title)
                    && "Spam".equals(NativeInboxController.ThreadList.SPAM.title)
                    && "Archived".equals(NativeInboxController.ThreadList.ARCHIVED.title), "list headings");

            // A conversation opened from a list returns to that list.
            h.view.showList(NativeInboxController.ThreadList.REQUESTS);
            h.drain();
            h.complete(null, null, page("more-requests", FIRST, SECOND, OLDER, OLDEST));
            h.rows.setSelectionFromTop(1, -7);
            h.drain();
            h.row(1, null).performClick();
            h.drain();
            check("Back to Message requests".contentEquals(h.back.getContentDescription()), "Back names the list");
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            LinearLayout bar = (LinearLayout) part(h.rootView, 7);
            session.checks.remove(0).accept(Kind.REQUEST);
            TextView held = (TextView) h.rootView.getChildAt(h.rootView.getChildCount() - 2);
            check(bar.getVisibility() == View.GONE && held.getVisibility() == View.VISIBLE
                    && "Accept this request to reply".contentEquals(held.getText()), "a reason instead of the composer");
            // Accepting it elsewhere changes its route and the composer returns.
            session.routeChanges.put(SECOND.threadId, 1L);
            h.view.refreshSend();
            session.checks.remove(0).accept(Kind.PLAIN);
            check(bar.getVisibility() == View.VISIBLE && held.getVisibility() == View.GONE, "sendable without a restart");
            session.routeChanges.put(SECOND.threadId, 2L);
            h.view.refreshSend();
            session.checks.remove(0).accept(Kind.SPAM);
            check(bar.getVisibility() == View.GONE && held.getVisibility() == View.VISIBLE
                    && held.getText().toString().contains("Spam"), "spam has its own wording");
            h.view.back();
            h.drain();
            check(held.getVisibility() == View.GONE, "the reason leaves with the conversation");
            check(h.exits == 0 && "Message requests".contentEquals(h.title.getText()), "Back to the list, not Chats");
            h.anchor(1, -7);

            // New rows refresh the list on show and keep it there.
            h.rows.setSelectionFromTop(0, 0);
            h.view.back();
            h.drain();
            h.view.showList(NativeInboxController.ThreadList.ARCHIVED);
            h.drain();
            h.complete(null, null, page(null, FIRST));
            NativeInbox.Changes.publish("/fixture/inbox.sqlite", "local-owner");
            h.drain();
            h.complete(null, null, page(null, SECOND, FIRST));
            check(h.requestedList == NativeInboxController.ThreadList.ARCHIVED
                    && "Archived".contentEquals(h.title.getText()) && h.adapter.getCount() == 2, "refreshed in place");
            saved = h.view.saveState();
        }
        senderForNext = session;
        featuresForNext = signedInFeatures();
        try (Inbox h = new Inbox(saved)) {
            check("Archived".contentEquals(h.title.getText()) && h.adapter.getCount() == 2 && h.worker.isEmpty(),
                    "a recreated view shows the same list");
            h.view.back();
            h.drain();
            // Chats was saved too. It reads again only because rows arrived meanwhile.
            check("Pigeon".contentEquals(h.title.getText()) && h.exits == 0 && h.adapter.getCount() == 4,
                    "Chats kept its rows across recreation");
            if (!h.worker.isEmpty()) h.complete(null, null, page(null, SECOND));
            h.view.back();
            check(h.exits == 1, "only Chats leaves the inbox");
        } finally { senderForNext = null; featuresForNext = null; }

        // A purely local inbox has no Settings, whatever its hooks say.
        featuresForNext = signedInFeatures();
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null, FIRST));
            check(headerAction(h, SETTINGS) == null, "no Settings without a signed-in source");
            h.controller.showList(NativeInboxController.ThreadList.SPAM);
            h.drain();
            check("Local inbox".contentEquals(h.title.getText()) && h.worker.isEmpty(), "and no folder list");
        } finally { featuresForNext = null; }
    }

    private static void savedReplyNavigation() {
        ScriptedSender session = new ScriptedSender();
        senderForNext = session;
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            NativeInboxCompose.Reply quote = NativeInboxCompose.Reply.from(OLDER);
            NativeInbox.Message reply = new NativeInbox.Message("reply", SECOND.threadId, "local-owner", "hi",
                    20, null, null, null, false, -1, null, false, NativeInbox.KIND_TEXT, false, false, null, quote);
            h.complete(SECOND.threadId, null, page(HISTORY, reply, OLDER));
            session.checks.remove(0).accept(Kind.READ_ONLY);
            LinearLayout row = h.row(1,null);
            TextView source = (TextView)row.getChildAt(2);
            check(source.isClickable() && source.getText().toString().contains("earlier text"),"saved quote opens the source without sending");
            h.row(0,row);
            check(!source.isClickable() && !source.performClick() && source.getContentDescription()==null,"recycled quote loses the old action");
            h.row(1,row);
            source.performClick();
            h.drain();
            check(!h.controller.state().viewingReply && h.controller.state().selectedMessageId == null
                    && h.worker.isEmpty() && h.adapter.getCount() == 2 && session.sent.isEmpty(),
                    "a loaded original is shown where it is: no new state, no read");
            h.view.back();
            h.drain();
            check(h.controller.state().screen == NativeInboxController.Screen.THREADS, "so Back leaves the chat");
        }
    }

    private static void quotedSend() {
        for (Kind route : new Kind[] {Kind.PLAIN, Kind.ENCRYPTED}) {
            ScriptedSender session = new ScriptedSender();
            senderForNext = session;
            try (Inbox h = new Inbox()) {
                senderForNext = null;
                h.complete(null, null, page(null, SECOND, FIRST));
                h.row(0, null).performClick();
                h.drain();
                h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
                session.checks.remove(0).accept(route);
                LinearLayout bar = (LinearLayout) part(h.rootView, 7);
                LinearLayout context = (LinearLayout) ((LinearLayout)bar.getChildAt(0)).getChildAt(1);
                LinearLayout entry = (LinearLayout) bar.getChildAt(1);
                EditText input = (EditText) entry.getChildAt(0);
                TextView send = (TextView) entry.getChildAt(1);
                input.setText("draft");
                for (int i = 0; i < 3; i++) {
                    h.row(0, null).getChildAt(4).performLongClick();
                    TextView reply = h.button("Reply");
                    check(reply != null && reply.performClick(), "reply action on a checked message");
                    check(context.getVisibility()==View.VISIBLE && ((TextView)context.getChildAt(0)).getText().toString().contains(OLDER.display()),
                            "quote chip includes the original");
                    if (i == 0) context.getChildAt(1).performClick();
                    else if (i == 1) h.view.back();
                    else {
                        check(send.performClick(), "one press queues a single reply");
                        send.performClick();
                        check(session.sent.size()==1 && session.sent.get(0).equals(SECOND.threadId+"|reply|"+route+"|"+OLDER.id+"|draft"),
                                "correct route, thread, target and draft");
                        check(context.getVisibility()==View.GONE && input.getText().length()==0, "quote consumed with draft");
                        session.outcomes.put(1L,new NativeSendFlow.Outcome("not_sent","not_connected",0));
                        h.view.refreshSend();
                        check(context.getVisibility()==View.VISIBLE && "draft".contentEquals(input.getText()) && session.sent.size()==1,
                                "a reply that never left restores both original and draft without retrying");
                        break;
                    }
                    check("draft".contentEquals(input.getText()) && context.getVisibility()==View.GONE && session.sent.isEmpty(),
                            "both Back and Cancel drop only the quote");
                }
            }
        }
    }

    // The send bar's edit mode: pre-fill, "Save edit", one edit request, one unsend request, cancel.
    private static void mentionsInSendBar() {
        ScriptedSender session = new ScriptedSender();
        java.util.List<java.util.List<Mentions.Member>> offered = new java.util.ArrayList<>();
        offered.add(java.util.Arrays.asList(new Mentions.Member("8", "Sammy", "Sam Sample"),
                new Mentions.Member("", "everyone", "")));
        int[] asked = {0};
        ArrayList<String> pictured = new ArrayList<>();
        senderForNext = session;
        featuresForNext = new NativeInboxView.Features() {
            public void avatar(TextView view, String thread) { pictured.add(thread); }
            public void openMedia(NativeInbox.Message row) {}
            public void pick(String thread, NativeSendBar bar) {}
            public void pickEmoji(Consumer<String> accept) {}
            public int accent(String thread) { return Palette.LIGHT.outgoing; }
            public void details(String thread, Runnable refresh, Runnable search) {}
            public void dispose() {}
            @Override public void mentionCandidates(String thread, Consumer<java.util.List<Mentions.Member>> ready) {
                asked[0]++;
                ready.accept(offered.get(0));
            }
        };
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            featuresForNext = null;
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            session.checks.remove(0).accept(Kind.PLAIN);
            LinearLayout bar = (LinearLayout) part(h.rootView, 7);
            LinearLayout list = (LinearLayout) ((LinearLayout) bar.getChildAt(0)).getChildAt(2);
            LinearLayout entry = (LinearLayout) bar.getChildAt(1);
            EditText input = (EditText) entry.getChildAt(4);
            TextView send = (TextView) entry.getChildAt(6);

            input.typeForTest("hi");
            check(list.getVisibility() == View.GONE && asked[0] == 0, "nothing is read without an @");
            pictured.clear();
            input.typeForTest("hi @");
            check(list.getVisibility() == View.VISIBLE && list.getChildCount() == 2 && asked[0] == 1, "members offered");
            check(pictured.subList(pictured.size() - 2, pictured.size()).equals(
                    java.util.Arrays.asList(NativeInboxAdapter.PERSON + "8", SECOND.threadId)), "each with a picture: " + pictured);
            LinearLayout sam = (LinearLayout) ((LinearLayout) list.getChildAt(0)).getChildAt(1);
            LinearLayout all = (LinearLayout) ((LinearLayout) list.getChildAt(1)).getChildAt(1);
            check("Sammy".contentEquals(((TextView) sam.getChildAt(0)).getText())
                    && "Sam Sample".contentEquals(((TextView) sam.getChildAt(1)).getText()), "a nickname over the name");
            check("@everyone".contentEquals(((TextView) all.getChildAt(0)).getText())
                    && "Mention everyone in this chat".contentEquals(((TextView) all.getChildAt(1)).getText()), "everyone");
            input.typeForTest("hi @sam");
            check(list.getChildCount() == 1 && asked[0] == 1, "filtered by the other name, read once");
            check("Mention Sammy, Sam Sample".equals(list.getChildAt(0).getContentDescription().toString()), "labelled row");
            list.getChildAt(0).performClick();
            check(input.getText().toString().equals("hi @Sammy ") && input.getSelectionEnd() == 10, "name inserted");
            check(list.getVisibility() == View.GONE && asked[0] == 1, "not offered again");
            check(input.spansForTest().size() == 1 && input.spansForTest().get(0)[0] == 3
                    && input.spansForTest().get(0)[1] == 9, "one styled span");
            send.performClick();
            check(session.sent.equals(java.util.Arrays.asList(SECOND.threadId + "|mention|null|hi @Sammy |[8][3, 6]")),
                    session.sent.toString());
            // A send that provably never left brings the text back with its name.
            session.outcomes.put(1L, new NativeSendFlow.Outcome("not_sent", "mention_changed", 0));
            h.view.refreshSend();
            check(input.getText().toString().equals("hi @Sammy ") && input.spansForTest().size() == 1, "restored");
            send.performClick();
            check(session.sent.size() == 2 && session.sent.get(1).endsWith("[8][3, 6]"), "still named");
            session.outcomes.put(2L, new NativeSendFlow.Outcome("confirmed", null, 0));
            h.view.refreshSend();

            // Editing inside a name makes it plain text.
            input.typeForTest("@sam");
            list.getChildAt(0).performClick();
            input.typeForTest("@Samy ");
            send.performClick();
            check(session.sent.get(2).equals(SECOND.threadId + "|@Samy "), session.sent.toString());
            session.outcomes.put(3L, new NativeSendFlow.Outcome("confirmed", null, 0));
            h.view.refreshSend();

            // Typed by their own name, that is the name written.
            input.typeForTest("@sample");
            list.getChildAt(0).performClick();
            check(input.getText().toString().equals("@Sam Sample "), "the name typed: " + input.getText());
            send.performClick();
            check(session.sent.get(3).equals(SECOND.threadId + "|mention|null|@Sam Sample |[8][0, 11]"), session.sent.toString());
            session.outcomes.put(4L, new NativeSendFlow.Outcome("confirmed", null, 0));
            h.view.refreshSend();

            // A chat with nobody to name, such as a one-to-one.
            offered.set(0, new java.util.ArrayList<>());
            input.typeForTest("@sam");
            check(list.getVisibility() == View.GONE, "nothing offered");
            send.performClick();
            check(session.sent.get(4).equals(SECOND.threadId + "|@sam"), "exactly the typed text");
        }
    }

    private static void editModeInSendBar() {
        Context context = new Context();
        LinearLayout parent = new LinearLayout(context);
        ScriptedSender session = new ScriptedSender();
        NativeSendBar bar = new NativeSendBar(context, parent, 1f, session, () -> {});
        LinearLayout root = (LinearLayout) parent.getChildAt(0);
        LinearLayout entry = (LinearLayout) root.getChildAt(1);
        EditText input = (EditText) entry.getChildAt(0);
        TextView send = (TextView) entry.getChildAt(1);
        bar.open("100");
        session.checks.remove(0).accept(Kind.ENCRYPTED);
        check(bar.canModify("100") && !bar.canModify("200"), "modify targets the open chat only");
        bar.startEdit("m1", "original text");
        check("original text".contentEquals(input.getText().toString()), "edit prefills the message text");
        check("Save edit".contentEquals(send.getText()), "the button offers to save the edit");
        input.setText("corrected text");
        check(send.performClick() && session.sent.get(0).equals("100|edit|m1|corrected text"), "one edit request, once");
        check(input.getText().length() == 0 && !bar.editing(), "the box empties and edit mode ends");
        session.outcomes.put(1L, new NativeSendFlow.Outcome("confirmed", null, 0));
        bar.refresh();
        check(bar.canModify("100"), "modifiable again once the edit ended");
        check(bar.unsend("100", "m2") && session.sent.get(1).equals("100|unsend|m2"), "one unsend request");
        session.outcomes.put(2L, new NativeSendFlow.Outcome("confirmed", null, 0));
        bar.refresh();
        input.setText("draft before editing");
        bar.startEdit("m3", "a draft edit");
        check("Save edit".contentEquals(send.getText()), "editing again labels the button");
        bar.cancelEdit();
        check("draft before editing".contentEquals(input.getText()) && !bar.editing(), "cancel restores the draft");
        bar.startEdit("m4", "another edit");
        bar.open("200");
        session.checks.remove(0).accept(Kind.ENCRYPTED);
        check(!bar.editing() && input.getText().length() == 0, "leaving the chat cancels the edit");
        bar.open("100");
        session.checks.remove(0).accept(Kind.ENCRYPTED);
        check("draft before editing".contentEquals(input.getText()), "the earlier draft returns after leaving edit mode");
        bar.startEdit("m5","replace this");
        input.setText("replacement");
        check(send.performClick() && "draft before editing".contentEquals(input.getText()), "save restores the draft too");
    }

    // The options panel offers Edit and Unsend on the person's own text message in an encrypted chat.
    private static void confirmPlainUnsend() {
        ScriptedSender sender=new ScriptedSender();
        senderForNext=sender;
        try (Inbox h=new Inbox()) {
            senderForNext=null;
            h.complete(null,null,page(null,SECOND,FIRST));
            h.row(0,null).performClick();
            h.drain();
            NativeInbox.Message own = new NativeInbox.Message("mine",SECOND.threadId,"local-owner","own text",20);
            h.complete(SECOND.threadId,null,page(HISTORY,own,OLDER));
            sender.checks.remove(0).accept(Kind.PLAIN);
            h.row(1, null).getChildAt(4).performLongClick();
            TextView unsend = h.button("Unsend");
            h.tap("Unsend");
            TextView confirm = h.button("Unsend for everyone");
            check(sender.sent.isEmpty() && confirm != null, "plain unsend only asks on the first press");
            h.view.back();
            confirm.performClick();
            unsend.performClick();
            check(sender.sent.isEmpty() && h.overlay() == null, "stale confirmation cannot delete");
            h.row(1, null).getChildAt(4).performLongClick();
            h.tap("Unsend");
            unsend.performClick();
            check(sender.sent.isEmpty(), "the closed overlay's button is not the second press");
            confirm = h.button("Unsend for everyone");
            confirm.performClick();
            confirm.performClick();
            check(sender.sent.size()==1 && sender.sent.get(0).endsWith("|unsend|mine") && h.overlay() == null,
                    "exactly one confirmed plain unsend");
        }
    }

    private static void editUnsendOwnMessage() {
        ScriptedSender session = new ScriptedSender();
        senderForNext = session;
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            NativeInbox.Message mine = new NativeInbox.Message("own-mid", SECOND.threadId, "local-owner", "my text message", 5);
            h.complete(SECOND.threadId, null, page(HISTORY, OLDER, mine));
            TextView body = (TextView) h.row(0, null).getChildAt(4);
            body.performLongClick();
            check(h.overlay() == null, "nothing before the thread is sendable");
            session.checks.remove(0).accept(Kind.ENCRYPTED);
            body.performLongClick();
            check(h.overlay() != null, "overlay shown");
            check("Reply,Edit,Unsend,More".equals(labels(h.bar())), "own message: " + labels(h.bar()));
            h.tap("Edit");
            check(h.overlay() == null, "closes on edit");
            LinearLayout bar = (LinearLayout) part(h.rootView, 7);
            LinearLayout entry = (LinearLayout) bar.getChildAt(1);
            EditText input = (EditText) entry.getChildAt(0);
            TextView send = (TextView) entry.getChildAt(1);
            check("my text message".contentEquals(input.getText().toString()), "edit prefills the message");
            check("Save edit".contentEquals(send.getText()), "the send bar is in edit mode");
        }
    }

    /** The chat with yourself, plain or encrypted, is listed and headed with the account's own name. */
    private static void chatWithYourselfIsNamedAfterYou() {
        String encryptedKey = "1000000000000071", own = "local-owner";
        for (boolean encrypted : new boolean[] {true, false}) {
            ScriptedSender session = new ScriptedSender();
            senderForNext = session;
            try (Inbox h = new Inbox()) {
                senderForNext = null;
                String thread = encrypted ? encryptedKey : own;
                NativeInbox.Message mine = encrypted
                        ? new NativeInbox.Message("empty", thread, "", "", 1000, null, null, "Me Synthetic", true, 0, null, false)
                        : new NativeInbox.Message("mid.self", thread, own, "sample note", 1000, null, null,
                                "Me Synthetic", false, 0, "Me Synthetic", true);
                check("Me Synthetic".equals(NativeWebInbox.title(mine)), "the chat's own name is its title");
                h.complete(null, null, page(null, mine));
                String described = h.row(0, null).getContentDescription().toString();
                check(described.startsWith("Me Synthetic. ") && !described.contains(thread),
                        "listed under your name, not the number: " + described);
                check(encrypted || described.contains("You: sample note"), "your own words are yours: " + described);
                h.row(0, null).performClick();
                h.drain();
                h.complete(thread, null, page(null, mine));
                check("Me Synthetic".contentEquals(h.title.getText()), "headed with your name: " + h.title.getText());
            }
        }
        check("1000000000000071".equals(NativeWebInbox.title(new NativeInbox.Message("empty", "1000000000000071", "", "",
                1000, null, null, null, true, 0, null, false))), "without any saved name the number is all there is");
    }

    private static void howFarOurNewestMessageGot() {
        ScriptedSender session = new ScriptedSender();
        senderForNext = session;
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            java.util.function.Supplier<NativeInbox.Message> ours = () -> new NativeInbox.Message("team", "team",
                    "local-owner", "Dinner?", 1000, null, null, "Team", true, 0, null, true);
            NativeInbox.Message sent = ours.get(), delivered = ours.get(), read = ours.get(), fresh = ours.get();
            delivered.delivered = true;
            read.delivered = true;
            read.readers = new String[] {"8", "Ada", "9", "", "10", "Bo", "11", "Cy"};
            fresh.marked = true;
            NativeInbox.Message theirs = new NativeInbox.Message("team", "team", "8", "Yes", 1000,
                    null, null, "Team", true, 0, null, true);
            h.complete(null, null, page(null, sent, delivered, read, fresh, theirs));
            LinearLayout row = h.row(0, null);
            LinearLayout sign = (LinearLayout) ((LinearLayout) ((LinearLayout) row.getChildAt(1)).getChildAt(1)).getChildAt(1);
            check(sign.getVisibility() == View.GONE && row.getContentDescription().toString().contains(". Sent. "),
                    "sent is said, not drawn: " + row.getContentDescription());
            row = h.row(1, row);
            check(sign.getVisibility() == View.GONE && row.getContentDescription().toString().contains(". Delivered. "),
                    "nor is delivered");
            row = h.row(2, row);
            check(sign.getVisibility() == View.VISIBLE && "A".contentEquals(((TextView) sign.getChildAt(0)).getText())
                    && sign.getChildAt(2).getVisibility() == View.VISIBLE && sign.getChildCount() == 3
                    && row.getContentDescription().toString().contains(". Seen. "), "three readers at most");
            row = h.row(3, row);
            check(sign.getVisibility() == View.GONE && !row.getContentDescription().toString().contains("Sent."),
                    "a chat marked unread shows its dot alone");
            read.reacted = new String[] {"😆", "Ada", "2"};
            row = h.row(2, row);
            check(sign.getVisibility() == View.GONE && row.getContentDescription().toString().contains("Ada reacted 😆 to your"),
                    "a reaction is newer than who read it: " + row.getContentDescription());
            h.row(4, row);
            check(sign.getVisibility() == View.GONE, "nothing for someone else's message");
        }
    }

    private static void signedInRows() {
        ScriptedSender session = new ScriptedSender();
        senderForNext = session;
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            NativeInbox.Message team = new NativeInbox.Message("team", "team", "local-owner", "Dinner?",
                    1000, null, null, "Team", true, 3, null, true);
            NativeInbox.Message empty = new NativeInbox.Message("empty", "empty", "", "", 900,
                    null, null, "Empty", true, 0, null, false);
            team.chatPinned = true;
            team.chatMuted = true;
            h.complete(null, null, page(null, team, empty));
            LinearLayout row = h.row(0, null);
            check(row.getContentDescription().toString().startsWith("Team. Pinned. ")
                    && row.getChildAt(3).getVisibility() == View.VISIBLE, "a pinned chat says so and shows the sign");
            ViewGroup heading = (ViewGroup) ((ViewGroup) row.getChildAt(1)).getChildAt(0);
            check(heading.getChildAt(1).getVisibility() == View.VISIBLE
                    && row.getContentDescription().toString().contains("Messages muted"), "muted for the account shows the bell");
            check(row.getContentDescription().toString().contains("You: Dinner?")
                    && row.getContentDescription().toString().contains("3 unread")
                    && row.getChildAt(2).getVisibility() == View.VISIBLE, "owner preview and unread dot");
            check(h.row(1, row) == row && row.getContentDescription().toString().contains(NativeWebInbox.EMPTY)
                    && !row.getContentDescription().toString().contains("Dinner")
                    && row.getChildAt(2).getVisibility() == View.GONE, "recycled row clears preview and dot");
            check(!row.getContentDescription().toString().contains("Pinned")
                    && row.getChildAt(3).getVisibility() == View.GONE, "a recycled row loses the pin sign");
            row.performClick();
            h.complete("empty", null, page(null));
            h.notice(NativeWebInbox.EMPTY + ".");
            check("End-to-end encrypted · Read-only".contentEquals(h.banner.getText()), "encryption visible before sending is enabled");
            session.checks.remove(0).accept(Kind.ENCRYPTED);
            check(h.banner.getText().toString().equals(NativeSendBar.ENCRYPTED_NOTICE)
                    && session.sent.isEmpty(), "empty encrypted chat uses the normal permission check");
            h.view.back();
            h.drain();
            h.row(0, null).performClick();
            NativeInbox.Message mine = new NativeInbox.Message("a", "team", "local-owner", "Hi", 1);
            NativeInbox.Message peer = new NativeInbox.Message("b", "team", "other", "Hello", 2);
            h.complete("team", null, page(null, peer, mine));
            LinearLayout bubble = h.row(0, null);
            TextView text = (TextView) bubble.getChildAt(4);
            check(bubble.getGravity() == android.view.Gravity.END && text.getCurrentTextColor() == android.graphics.Color.WHITE
                    && "You. Hi. Sent".contentEquals(text.getContentDescription()), "outgoing message aligned and labelled");
            check(h.row(1, bubble) == bubble && bubble.getGravity() == android.view.Gravity.START
                    && text.getCurrentTextColor() != android.graphics.Color.WHITE
                    && text.getContentDescription() == null, "incoming message resets recycled outgoing style");
        }
    }

    /** What TalkBack reads for the composer field, as Android asks the view for it. */
    private static CharSequence spoken(EditText input) {
        android.view.accessibility.AccessibilityNodeInfo info = new android.view.accessibility.AccessibilityNodeInfo();
        input.onInitializeAccessibilityNodeInfo(info);
        check(info.getHintText() != null && (input.getText().length() > 0 || info.getHintText().equals(info.getText())),
                "an empty field reads as its label");
        return info.getHintText();
    }

    /** Header pictures as {@code ChatMedia} paints them: only when one is saved. */
    private static final class HeaderFeatures implements NativeInboxView.Features {
        final java.util.List<String> asked = new java.util.ArrayList<>();
        android.graphics.drawable.Drawable picture;

        public void avatar(TextView view, String key) {}
        public void openMedia(NativeInbox.Message row) {}
        public void pick(String thread, NativeSendBar bar) {}
        public int accent(String thread) { return Palette.LIGHT.outgoing; }
        public void details(String thread, Runnable refresh, Runnable search) {}
        public void dispose() {}
        @Override public void headerAvatar(TextView title, String thread) {
            asked.add(thread);
            if (thread != null && picture != null) title.setCompoundDrawablesRelative(picture, null, null, null);
        }
    }

    /** The open chat's header: its initial or picture, and the encryption line under the name. */
    private static void chatHeaderShowsInitialAndStatus() {
        // Width in dp, text size, and whether the line fits under the name.
        float[][] screens = {{411, 1, 1}, {411, 2, 0}, {320, 1, 0}, {891, 2, 1}};
        for (float[] screen : screens) {
            for (boolean encrypted : new boolean[] {true, false}) {
                android.content.res.Configuration.current = new android.content.res.Configuration();
                android.content.res.Configuration.current.screenWidthDp = (int) screen[0];
                android.content.res.Configuration.current.fontScale = screen[1];
                ScriptedSender session = new ScriptedSender();
                HeaderFeatures look = new HeaderFeatures();
                senderForNext = session;
                featuresForNext = look;
                try (Inbox h = new Inbox()) {
                    senderForNext = null;
                    featuresForNext = null;
                    NativeInbox.Message team = new NativeInbox.Message("team", "team", "local-owner", "Dinner?",
                            1000, null, null, "Team", encrypted, 0, null, true);
                    h.complete(null, null, page(null, team));
                    check(h.face.getCompoundDrawablesRelative()[0] == null, "the list's title has no picture");
                    h.row(0, null).performClick();
                    h.drain();
                    h.complete("team", null, page(null, team));
                    session.checks.remove(0).accept(encrypted ? Kind.ENCRYPTED : Kind.PLAIN);
                    Object drawn = h.face.getCompoundDrawablesRelative()[0];
                    check(drawn instanceof InitialDrawable, "a chat without a picture shows its initial");
                    InitialDrawable initial = (InitialDrawable) drawn;
                    check("T".equals(initial.letter) && initial.color == NativeInboxAdapter.avatarColor("team")
                            && initial.getBounds().width() == NativeInboxView.FACE_DP, "the list's initial and color");
                    android.graphics.Canvas canvas = new android.graphics.Canvas();
                    initial.draw(canvas);
                    check(canvas.drawn.toString().contains("circle " + Integer.toHexString(initial.color))
                            && canvas.drawn.toString().contains("text T ffffffff"), "a white letter on a circle");
                    check("team".equals(look.asked.get(look.asked.size() - 1)), "its picture is asked for");

                    boolean beside = screen[2] == 1;
                    check(h.bar.getChildCount() == (beside ? 1 : 2), "the line's place at " + screen[0] + " x " + screen[1]);
                    check(h.banner.getEllipsize() == null && h.banner.getMaxLines() == Integer.MAX_VALUE
                            && (encrypted ? h.banner.getVisibility() == View.VISIBLE
                                            && "End-to-end encrypted".contentEquals(h.banner.getText())
                                    : h.banner.getVisibility() == View.GONE),
                            "an encrypted chat says so, another open one has no line: " + h.banner.getText());

                    // A picture replaces the initial, and a removed one gives way to it again.
                    look.picture = new android.graphics.drawable.Drawable();
                    h.view.refreshAppearance();
                    check(h.face.getCompoundDrawablesRelative()[0] == look.picture, "the chat's picture");
                    check(h.face.isClickable() && h.rows.getPaddingBottom() == 8,
                            "it opens the details too, and the newest message keeps clear of the box");
                    look.picture = null;
                    h.view.refreshAppearance();
                    check(h.face.getCompoundDrawablesRelative()[0] instanceof InitialDrawable,
                            "a removed picture leaves the initial");

                    h.view.back();
                    h.drain();
                    check(h.face.getCompoundDrawablesRelative()[0] == null
                            && look.asked.get(look.asked.size() - 1) == null, "the list lets go of the chat's picture");
                } finally {
                    senderForNext = null;
                    featuresForNext = null;
                    android.content.res.Configuration.current = new android.content.res.Configuration();
                }
            }
        }
    }

    private static void draftsStayInTheirChat() {
        Context context = new Context();
        LinearLayout parent = new LinearLayout(context);
        ScriptedSender session = new ScriptedSender();
        NativeSendBar bar = new NativeSendBar(context, parent, 1f, session, () -> {});
        LinearLayout root = (LinearLayout) parent.getChildAt(0);
        EditText input = (EditText) ((LinearLayout) root.getChildAt(1)).getChildAt(0);
        bar.open("100");
        session.checks.remove(0).accept(Kind.ENCRYPTED);
        check("Write an encrypted message".contentEquals(spoken(input)) && "Message".contentEquals(input.getHint()),
                "encrypted composer");
        check(input.isHorizontallyScrollable(), "the hint stays on one line");
        LinearLayout entry = (LinearLayout) root.getChildAt(1);
        for (int i = 0; i < entry.getChildCount(); i++) {
            View child = entry.getChildAt(i);
            check(child.getLayoutParams().height == -2, "no fixed height around composer text");
        }
        long picker = bar.generation();
        check(bar.acceptsFile("100",picker), "picker bound to an allowed encrypted chat");
        input.setText("first draft");
        check(!input.isHorizontallyScrollable(), "typed text still wraps");
        input.setText("");
        check(input.isHorizontallyScrollable(), "and the empty box is one line again");
        input.setText("first draft");
        bar.open("200");
        check(!bar.visible() && input.getText().length() == 0, "clear immediately while checking");
        session.checks.remove(0).accept(Kind.PLAIN);
        check(bar.visible() && bar.notice().isEmpty()
                && "Write a message".contentEquals(spoken(input)) && "Message".contentEquals(input.getHint()),
                "plain composer never promises encryption");
        input.setText("second draft");
        bar.close();
        bar.open("100");
        session.checks.remove(0).accept(Kind.PLAIN);
        check(input.getText().length() == 0, "no draft after a change in encryption");
        check(!bar.acceptsFile("100",picker) && bar.acceptsFile("100",bar.generation()), "stale picker rejected even on a matching chat ID");
        bar.open("100");
        session.checks.remove(0).accept(Kind.ENCRYPTED);
        check("first draft".contentEquals(input.getText()), "encrypted draft returns to its own chat");
        bar.open("200");
        session.checks.remove(0).accept(Kind.PLAIN);
        check("second draft".contentEquals(input.getText()), "plain draft returns to its own chat");
        bar.dispose();
        check(input.getText().length() == 0 && session.sent.isEmpty(), "closing clears the box without sending");
    }

    private static final class DraftQueue implements ChatDrafts {
        final ArrayDeque<Runnable> jobs = new ArrayDeque<>();
        final java.util.Map<String,Draft> saved = new java.util.HashMap<>();
        boolean fail;
        public Slot open(Kind kind, String thread) {
            String key = kind + ":" + thread;
            return new Slot() {
                boolean closed;
                public boolean current() { return !closed; }
                public void close() { closed = true; }
                public void read(Consumer<Draft> done) {
                    jobs.add(() -> done.accept(fail ? null : saved.getOrDefault(key, Draft.EMPTY)));
                }
                public void write(Draft draft, Consumer<Boolean> done) {
                    jobs.add(() -> {
                        if (!fail) {
                            if (draft.empty()) saved.remove(key);
                            else saved.put(key, draft);
                        }
                        done.accept(!fail);
                    });
                }
            };
        }
        void run() { jobs.remove().run(); }
        void drain() { while (!jobs.isEmpty()) run(); }
    }

    /** {@link DraftQueue} with the signed-in store's ownership: the newest screen on a chat owns its draft. */
    private static final class OwnedDrafts implements ChatDrafts {
        final DraftQueue disk = new DraftQueue();
        private final java.util.Map<String,Object> owners = new java.util.HashMap<>();
        public Slot open(Kind kind, String thread) {
            String key = kind + ":" + thread;
            Object owner = new Object();
            owners.put(key, owner);
            Slot inner = disk.open(kind, thread);
            return new Slot() {
                public boolean current() { return owners.get(key) == owner; }
                public void close() { owners.remove(key, owner); }
                public void read(Consumer<Draft> done) { inner.read(done); }
                public void write(Draft draft, Consumer<Boolean> done) {
                    if (current()) inner.write(draft, ok -> done.accept(ok && current()));
                    else done.accept(false);
                }
            };
        }
        String saved() {
            String all = "";
            for (ChatDrafts.Draft draft : disk.saved.values()) all += draft.text;
            return all;
        }
    }

    /** The app and a bubble on one chat: one of them owns its draft, and only that one sends. */
    private static void twoScreensOneDraft() {
        OwnedDrafts drafts = new OwnedDrafts();
        ChatEditor app = new ChatEditor(drafts);
        app.open(Kind.PLAIN);
        drafts.disk.drain();
        app.input.setText("typed in the app");
        app.bar.flushDraft();
        drafts.disk.drain();
        check("typed in the app".equals(drafts.saved()), "leaving a screen writes its draft at once");

        ChatEditor bubble = new ChatEditor(drafts);
        bubble.open(Kind.PLAIN);
        drafts.disk.drain();
        check("typed in the app".contentEquals(bubble.input.getText()), "the other screen reads it");
        app.bar.refresh();
        check(!app.input.isEnabled() && app.status.getText().toString().contains("open in another screen"),
                "the screen that lost the draft says so");
        app.send.performClick();
        drafts.disk.drain();
        check(app.sender.sent.isEmpty(), "and cannot send");

        bubble.send.performClick();
        drafts.disk.drain();
        check(bubble.sender.sent.size() == 1 && app.sender.sent.isEmpty(), "one owner of each send");
        app.bar.reclaim();
        drafts.disk.drain();
        check(app.input.isEnabled() && app.input.getText().length() == 0, "what was sent does not come back");
        app.bar.reclaim();
        check(drafts.disk.jobs.isEmpty(), "a screen that owns its draft reads nothing again");

        // The saved draft is erased right after Send; losing the window then must not write it back.
        app.input.setText("saved once");
        app.bar.flushDraft();
        drafts.disk.drain();
        app.input.setText("saved once, then more");
        app.send.performClick();
        app.bar.flushDraft();
        drafts.disk.drain();
        check(app.sender.sent.size() == 1 && drafts.saved().isEmpty(), "nothing already sent is left as a draft");
        app.bar.dispose();

        // A send that fails after the other screen took the chat keeps its text for the screen that sent it.
        bubble.sender.outcomes.put(1L, new NativeSendFlow.Outcome("not_sent", "not_connected", 0));
        ChatEditor later = new ChatEditor(drafts);
        later.open(Kind.PLAIN);
        drafts.disk.drain();
        bubble.bar.refresh();
        check(bubble.input.getText().length() == 0, "no text is put into a screen that does not own the draft");
        later.bar.dispose();
        bubble.bar.reclaim();
        drafts.disk.drain();
        check("typed in the app".contentEquals(bubble.input.getText()), "it comes back when the screen is used again");
        bubble.bar.dispose();
        drafts.disk.drain();
        check("typed in the app".equals(drafts.saved()), "and closing that screen loses nothing");
    }

    /** Losing the window writes what is in the send box; saving the screen's state alone does not. */
    private static void leavingAScreenWritesTheSendBox() {
        ScriptedSender session = new ScriptedSender();
        OwnedDrafts drafts = new OwnedDrafts();
        senderForNext = session;
        featuresForNext = themed(Palette.LIGHT, 0, drafts);
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            featuresForNext = null;
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            session.checks.remove(0).accept(Kind.PLAIN);
            drafts.disk.drain();
            EditText box = sendBox(h.rootView);
            box.setText("half a sentence");
            h.view.saveState();
            drafts.disk.drain();
            check(drafts.saved().isEmpty(), "the screen state does not hold the send box");
            h.view.keepDraft();
            drafts.disk.drain();
            check("half a sentence".equals(drafts.saved()), "leaving the window writes it at once");

            ChatEditor bubble = new ChatEditor(drafts);
            bubble.bar.open(SECOND.threadId);
            bubble.sender.checks.remove(0).accept(Kind.PLAIN);
            drafts.disk.drain();
            bubble.input.setText("finished in the bubble");
            bubble.bar.flushDraft();
            drafts.disk.drain();
            h.view.reclaimDraft();
            drafts.disk.drain();
            check("finished in the bubble".contentEquals(box.getText()), "coming back reads what was written since");
            check(session.sent.isEmpty() && bubble.sender.sent.isEmpty(), "none of this sends");
        }
    }

    /** The text box of the send bar, told apart from the search box by its hint. */
    private static EditText sendBox(View view) {
        if (view instanceof EditText && ((EditText) view).getHint() != null
                && "Message".contentEquals(((EditText) view).getHint())) return (EditText) view;
        if (!(view instanceof ViewGroup)) return null;
        ViewGroup group = (ViewGroup) view;
        for (int i = 0; i < group.getChildCount(); i++) {
            EditText found = sendBox(group.getChildAt(i));
            if (found != null) return found;
        }
        return null;
    }

    private static final class ChatEditor {
        final ScriptedSender sender;
        final NativeSendBar bar;
        final EditText input;
        final TextView send, status, quote;
        final LinearLayout mode;
        ChatEditor(ChatDrafts drafts) {
            this(drafts, new ScriptedSender());
        }
        ChatEditor(ChatDrafts drafts, ScriptedSender sender) {
            this.sender = sender;
            Context context = new Context();
            LinearLayout parent = new LinearLayout(context);
            bar = new NativeSendBar(context, parent, 1f, sender, () -> {}, themed(Palette.LIGHT, 0, drafts));
            LinearLayout root = (LinearLayout) parent.getChildAt(0);
            LinearLayout state = (LinearLayout) root.getChildAt(0);
            LinearLayout row = (LinearLayout) root.getChildAt(1);
            input = (EditText) row.getChildAt(4);
            send = (TextView) row.getChildAt(row.getChildCount()-1);
            status = (TextView) state.getChildAt(0);
            mode = (LinearLayout) state.getChildAt(1);
            quote = (TextView) mode.getChildAt(0);
        }
        void open(Kind route) {
            bar.open(OLDER.threadId);
            sender.checks.remove(0).accept(route);
        }
    }

    private static void signedInDraftRows() {
        ArrayDeque<Consumer<String>> callbacks = new ArrayDeque<>();
        ChatDrafts previews = new ChatDrafts() {
            public Slot open(Kind route, String thread) { throw new AssertionError("preview takes no ownership"); }
            public void preview(boolean encrypted, String thread, Consumer<String> done) { callbacks.add(done); }
        };
        boolean[] allowed = {true};
        NativeInboxAdapter adapter = new NativeInboxAdapter(new Context(),1f,m -> {},p -> {},m -> {},r -> {});
        adapter.showWebThreads(m -> false);
        adapter.showDrafts(previews, () -> allowed[0]);
        adapter.submit(NativeInboxController.Screen.THREADS,Arrays.asList(FIRST, SECOND),null,java.util.Collections.emptyList());
        LinearLayout row = (LinearLayout) adapter.getView(0, null, null);
        adapter.getView(1, row, null);
        callbacks.remove().accept("wrong chat");
        check(!row.getContentDescription().toString().contains("wrong chat"),"delayed draft cannot leak into a recycled row");
        callbacks.remove().accept(" 🚲  meeting\n  plans ");
        TextView excerpt = (TextView)((LinearLayout)((LinearLayout)row.getChildAt(1)).getChildAt(1)).getChildAt(0);
        check("Draft · 🚲 meeting plans".contentEquals(excerpt.getText()) && excerpt.getCurrentTextColor()==Palette.LIGHT.danger
                && row.getContentDescription().toString().contains("Draft · 🚲 meeting plans"),"draft preview and accessibility text");
        adapter.getView(0, row, null);
        check(!row.getContentDescription().toString().contains("meeting plans"), "rebind drops old preview immediately");
        callbacks.remove().accept("");
        check("Draft".contentEquals(excerpt.getText()),"quote-only draft has no excerpt");
        adapter.getView(0,row,null);
        allowed[0] = false;
        callbacks.remove().accept("hide");
        check(!row.getContentDescription().toString().contains("hide"), "off at delivery hides the preview");
        adapter.getView(0,row,null);
        check(callbacks.isEmpty() && !excerpt.getText().toString().startsWith("Draft"), "sending off requests no draft");
        allowed[0] = true;
        adapter.getView(1,row,null);
        adapter.submit(NativeInboxController.Screen.SEARCH,java.util.Collections.singletonList(FIRST),null,java.util.Collections.emptyList());
        callbacks.remove().accept("old list");
        check(!row.getContentDescription().toString().contains("old list"),"retired list ignores callback");
        adapter.getView(0,row,null);
        check(callbacks.isEmpty(),"message search never asks for a private draft");
    }

    private static void signedInQuickEmoji() {
        for (Kind route : new Kind[]{Kind.PLAIN,Kind.ENCRYPTED}) {
            DraftQueue disk = new DraftQueue();
            ChatEditor chat = new ChatEditor(disk);
            chat.open(route);
            disk.drain();
            chat.bar.setQuickEmoji("not emoji");
            check(NativeSendBar.LIKE.contentEquals(chat.send.getText()), "invalid metadata falls back to a like");
            chat.bar.setQuickEmoji("🦋");
            check("🦋".contentEquals(chat.send.getText()) && "Send 🦋".contentEquals(chat.send.getContentDescription())
                    && chat.sender.sent.isEmpty(), "the selected symbol is visible and has no automatic action");
            chat.input.setText("test");
            chat.bar.setQuickEmoji("👍🏽");
            check("Send".contentEquals(chat.send.getText()) && "test".contentEquals(chat.input.getText()),
                    "updating the shortcut preserves an active draft");
            chat.input.setText("");
            chat.bar.startReply(OLDER);
            chat.bar.pauseTyping();
            disk.drain();
            check("👍🏽".contentEquals(chat.send.getText()) && chat.send.performClick() && chat.sender.sent.size()==1,
                    "a quoted shortcut leaves at the tap");
            chat.bar.setQuickEmoji("🍋");
            disk.drain();
            check(chat.sender.sent.size()==1 && chat.sender.sent.get(0).equals(OLDER.threadId+"|reply|"+route+"|"+OLDER.id+"|👍🏽"),
                    "only the symbol visible at the tap is sent");
            chat.bar.dispose();
        }
    }

    private static void signedInDraftPersistence() {
        for (Kind route : new Kind[]{Kind.PLAIN, Kind.ENCRYPTED}) {
            DraftQueue disk = new DraftQueue();
            ChatEditor first = new ChatEditor(disk);
            first.open(route);
            check(!first.input.isEnabled() && !first.send.performClick() && !first.bar.canModify(OLDER.threadId),
                    "wait for draft before accepting changes");
            disk.run();
            first.input.setText("initial");
            first.input.setText("first 🍎");
            first.bar.startReply(OLDER);
            check(first.input.runDelayed() && disk.jobs.size()==1, "debounce typing and quote into one save");
            first.input.setText("latest 🍎");
            first.bar.startEdit("own","edit text");
            first.bar.pauseTyping();
            check(!first.input.runDelayed() && disk.jobs.size()==2,"pause flushes displaced draft");
            first.bar.dispose();
            ChatEditor second = new ChatEditor(disk);
            second.open(route);
            disk.drain();
            check("latest 🍎".contentEquals(second.input.getText()) && second.mode.getVisibility()==View.VISIBLE
                    && second.quote.getText().toString().contains(OLDER.body) && second.sender.sent.isEmpty(),
                    "reopen restores latest text and quote, never edit mode or a send");
            check(second.send.performClick() && second.send.performClick() && second.input.isEnabled()
                    && second.sender.sent.size()==1
                    && second.sender.sent.get(0).endsWith("|reply|"+route+"|"+OLDER.id+"|latest 🍎")
                    && second.input.getText().length()==0 && second.mode.getVisibility()==View.GONE,
                    "one tap is one request at once, a second tap on it no reaction, and the box is free");
            disk.fail=true;
            disk.run();
            check(second.sender.sent.size()==1 && second.input.getText().length()==0 && disk.saved.size()==1
                    && second.input.runDelayed(), "a failed erase is tried again and sends nothing");
            disk.fail=false;
            disk.drain();
            check(disk.saved.isEmpty(), "the submitted text is off the disk");
            second.input.setText("final body");
            check(second.input.runDelayed() && second.send.performClick() && second.sender.sent.size()==2,
                    "a press during a pending save, while the first is on its way");
            disk.drain();
            check(disk.saved.isEmpty() && !second.input.runDelayed(), "the erase comes after the older save");
            second.sender.connection++;
            second.input.setText("kept");
            second.send.performClick();
            check(second.sender.sent.size()==2 && "kept".contentEquals(second.input.getText()),"a new connection waits for its route check");
            second.input.setText("");
            second.bar.refresh();
            second.sender.checks.remove(0).accept(route);
            disk.drain();
            second.sender.outcomes.put(2L,new NativeSendFlow.Outcome("unconfirmed","timed_out",0));
            second.sender.outcomes.put(1L,new NativeSendFlow.Outcome("unconfirmed","timed_out",0));
            second.bar.refresh();
            second.bar.dispose();
            ChatEditor third = new ChatEditor(disk);
            third.open(route);
            disk.drain();
            check(third.input.getText().length()==0 && third.mode.getVisibility()==View.GONE && disk.saved.isEmpty(),
                    "unknown delivery never revives on reopen");
            third.bar.startReply(OLDER);
            third.bar.pauseTyping();
            third.bar.close();
            third.open(route);
            disk.drain();
            check(third.input.getText().length()==0 && third.mode.getVisibility()==View.VISIBLE, "quote alone is a draft");
            check(third.bar.cancelMode() && third.input.runDelayed(),"cancel saves removal");
            disk.run();
            check(disk.saved.isEmpty(), "canceled quote stays removed");
            third.input.setText("cannot send");
            third.bar.startReply(OLDER);
            third.send.performClick();
            third.sender.outcomes.put(1L,new NativeSendFlow.Outcome("not_sent","unknown_message",0));
            third.bar.refresh();
            third.bar.dispose();
            disk.drain();
            check(disk.saved.size()==1 && disk.saved.values().iterator().next().quote.id.equals(OLDER.id),
                    "positive not-sent result returns text and quote to disk");
            ChatEditor fourth = new ChatEditor(disk);
            fourth.open(route);
            fourth.open(route==Kind.PLAIN ? Kind.ENCRYPTED : Kind.PLAIN);
            disk.run();
            check(!fourth.input.isEnabled() && fourth.input.getText().length()==0,"old callback ignored after route change");
            disk.run();
            check(fourth.input.isEnabled() && fourth.input.getText().length()==0, "draft never crosses routes");
            disk.fail=true;
            fourth.open(route);
            disk.run();
            check(!fourth.input.isEnabled() && !fourth.send.performClick() && fourth.status.getText().toString().contains("Reopen"),
                    "unreadable draft cannot be sent or overwritten");
            fourth.bar.dispose();
            check(disk.jobs.isEmpty() && disk.saved.size()==1, "failed load does not erase");
        }
    }

    private static void signedInSendRecreation() {
        for (Kind route : new Kind[]{Kind.PLAIN, Kind.ENCRYPTED}) {
            for (String outcome : new String[]{"confirmed", "rejected", "unconfirmed", "not_sent", "newer", "changed"}) {
                DraftQueue disk = new DraftQueue();
                ChatEditor original = new ChatEditor(disk);
                original.open(route);
                disk.drain();
                original.bar.startReply(OLDER);
                original.input.setText("first body");
                original.send.performClick();
                check(original.sender.sent.size()==1, "only the initial button press dispatches");
                if (outcome.equals("newer")) original.input.setText("second body");
                original.bar.pauseTyping();
                original.bar.dispose();
                if (outcome.equals("changed")) original.sender.revision++;
                ChatEditor next = new ChatEditor(disk, original.sender);
                next.bar.open(OLDER.threadId);
                boolean safe = outcome.equals("not_sent") || outcome.equals("newer") || outcome.equals("changed");
                next.sender.outcomes.put(1L,new NativeSendFlow.Outcome(safe ? "not_sent" : outcome,"unknown_message",0));
                if (safe) next.bar.refresh();
                next.sender.checks.remove(0).accept(route);
                disk.drain();
                check(next.sender.sent.size()==1 && next.status.getText().toString().contains("Sending"),
                        "recreated screen waits for outcome");
                next.bar.refresh();
                next.bar.refresh();
                check(next.sender.sent.size()==1 && next.send.isEnabled(), "the replacement screen never repeats the request");
                boolean back = outcome.equals("not_sent") || outcome.equals("rejected");
                String expected = back ? "first body" : outcome.equals("newer") ? "second body" : "";
                check(expected.contentEquals(next.input.getText()) && (next.mode.getVisibility()==View.VISIBLE)==back,
                        "restore text and quote only on the same verified route with an empty input and positive refusal");
                if (outcome.equals("unconfirmed")) {
                    check(next.status.getText().toString().contains("Not confirmed"), "a lost confirmation stays visible");
                    next.bar.dispose();
                    ChatEditor third = new ChatEditor(disk, original.sender);
                    third.open(route);
                    disk.drain();
                    check(third.input.getText().length()==0 && third.status.getText().toString().contains("Not confirmed"),
                            "repeated recreation cannot turn an unknown outcome into a draft");
                    third.bar.dispose();
                } else next.bar.dispose();
            }
        }
    }

    private static void signedInReconnection() {
        ChatEditor chat = new ChatEditor(new ChatDrafts.Memory());
        chat.open(Kind.PLAIN);
        chat.input.setText("unsubmitted");
        chat.input.setSelection(2,5);
        long initial = chat.bar.generation();
        chat.sender.routeChanges.put("other", 300L);
        chat.bar.refresh();
        check(chat.bar.acceptsFile(OLDER.threadId, initial) && chat.sender.checks.isEmpty(),
                "an unrelated update keeps the pending picker and skips a route read");
        chat.bar.voiceState(true);
        chat.sender.routeChanges.put("other", 301L);
        chat.bar.refresh();
        check(chat.bar.generation()==initial && chat.sender.checks.isEmpty(),
                "an unrelated update does not retire a recording");
        chat.bar.voiceState(false);
        chat.sender.online = false;
        chat.bar.refresh();
        check(!chat.send.performClick() && chat.input.isEnabled() && chat.bar.notice().contains("unavailable"),
                "offline preserves the draft, disables delivery and explains why");
        chat.sender.connection = 2;
        chat.sender.online = true;
        chat.bar.refresh();
        chat.bar.refresh();
        check(!chat.send.performClick() && chat.sender.checks.size()==1 && !chat.bar.acceptsFile(OLDER.threadId, initial),
                "reconnect schedules one route check and invalidates old pickers");
        chat.sender.checks.remove(0).accept(Kind.PLAIN);
        check("unsubmitted".contentEquals(chat.input.getText()) && chat.input.getSelectionStart()==2
                && chat.input.getSelectionEnd()==5 && chat.send.isEnabled(), "same route retains live editing state");
        chat.sender.revision++;
        check(!chat.bar.canReact(OLDER.threadId), "new metadata invalidates actions before next refresh");
        chat.bar.refresh();
        chat.sender.revision++;
        chat.sender.checks.remove(0).accept(Kind.PLAIN);
        check(!chat.send.performClick(), "outdated answer cannot authorize a send");
        chat.bar.refresh();
        chat.sender.checks.remove(0).accept(Kind.ENCRYPTED);
        check(chat.input.getText().length()==0 && chat.bar.encrypted() && chat.send.isEnabled(),
                "cutover opens an independent encrypted draft");
        chat.input.setText("this stays encrypted");
        chat.sender.revision++;
        chat.bar.refresh();
        chat.sender.checks.remove(0).accept(Kind.READ_ONLY);
        check(!chat.bar.visible() && !chat.input.isEnabled() && chat.input.getText().length()==0, "a group becomes read-only");
        chat.sender.revision++;
        chat.bar.refresh();
        chat.sender.checks.remove(0).accept(Kind.ENCRYPTED);
        check("this stays encrypted".contentEquals(chat.input.getText()), "recover eligible route and draft after late metadata");
        chat.bar.open(OLDER.threadId);
        chat.sender.checks.remove(0).accept(Kind.PLAIN);
        check("unsubmitted".contentEquals(chat.input.getText()) && chat.sender.sent.isEmpty(), "no automatic send or cross-route draft");
        chat.bar.dispose();
    }

    /** A feature set that only chooses a palette and a chat color; every other hook does nothing. */
    private static NativeInboxView.Features themed(Palette palette, int accent) {
        return themed(palette, accent, new ChatDrafts.Memory());
    }

    private static NativeInboxView.Features themed(Palette palette, int accent, ChatDrafts drafts) {
        return new NativeInboxView.Features() {
            public ChatDrafts drafts() { return drafts; }
            public void avatar(TextView view, String thread) { }
            public void openMedia(NativeInbox.Message row) { }
            public void pick(String thread, NativeSendBar bar) { }
            public int accent(String thread) { return accent; }
            public void details(String thread, Runnable refresh, Runnable search) { }
            public void dispose() { }
            @Override public Palette palette() { return palette; }
        };
    }

    /** The first message of a new encrypted chat comes under the person's ID; the chat itself follows. */
    private static void aChatOpenedBeforeItsRowFollowsIt() {
        ArrayList<String> asked = new ArrayList<>();
        ArrayDeque<Consumer<String>> pending = new ArrayDeque<>();
        featuresForNext = new NativeInboxView.Features() {
            public void avatar(TextView v, String id) {}
            public void openMedia(NativeInbox.Message m) {}
            public void pick(String thread, NativeSendBar bar) {}
            public int accent(String thread) { return 0xff115588; }
            public void details(String thread, Runnable refresh, Runnable search) {}
            public void chatHome(String id, Consumer<String> moved) { asked.add(id); pending.add(moved); }
            public void dispose() {}
        };
        senderForNext = new ScriptedSender();
        try (Inbox h = new Inbox()) {
            featuresForNext = null;
            senderForNext = null;
            h.complete(null,null,page(null,SECOND,FIRST));
            h.row(0,null).performClick();
            h.drain();
            h.complete(SECOND.threadId,null,page(null,SECOND));
            check(asked.isEmpty(), "a listed chat is where it belongs");
            h.controller.openThread("person");
            h.drain();
            h.complete("person",null,page(null));
            h.view.refreshHeading();
            check(asked.contains("person"), "one without a row is asked about");
            pending.remove().accept(FIRST.threadId);
            h.drain();
            h.complete(FIRST.threadId,null,page(null,FIRST));
            check(FIRST.threadId.equals(h.controller.state().selectedThreadId), "and the screen goes along with it");
            while (!pending.isEmpty()) pending.remove().accept(SECOND.threadId);
            h.drain();
            check(FIRST.threadId.equals(h.controller.state().selectedThreadId), "an old answer moves nothing");
        }
    }

    private static void latestConversationHeadingWins() {
        ArrayDeque<Consumer<String>> pending = new ArrayDeque<>();
        featuresForNext = new NativeInboxView.Features() {
            public void avatar(TextView v, String id) {}
            public void openMedia(NativeInbox.Message m) {}
            public void pick(String thread, NativeSendBar bar) {}
            public int accent(String thread) { return 0xff115588; }
            public void details(String thread, Runnable refresh, Runnable search) {}
            public void chatHeading(String id, Consumer<String> ready) { pending.add(ready); }
            public void dispose() {}
        };
        senderForNext = new ScriptedSender();
        try (Inbox h = new Inbox()) {
            featuresForNext = null;
            senderForNext = null;
            h.complete(null,null,page(null,SECOND,FIRST));
            h.row(0,null).performClick();
            h.drain();
            h.complete(SECOND.threadId,null,page(null,SECOND));
            check(pending.size()==1, "one heading lookup on navigation");
            h.view.refreshHeading();
            pending.removeLast().accept("Renamed chat");
            pending.removeFirst().accept("Stale chat");
            check("Renamed chat".contentEquals(h.title.getText()), "newest title wins reversed completion");
            h.view.refreshHeading();
            h.view.back();
            h.drain();
            pending.remove().accept("Wrong screen");
            check(!"Wrong screen".contentEquals(h.title.getText()), "an old header callback cannot change the list title");
        }
    }

    private static void appearanceRefreshKeepsTheOpenEditor() {
        int[] state = {0xff773366,0};
        boolean[] failed = {false};
        String[] shown = {null};
        ScriptedSender session = new ScriptedSender();
        java.util.List<String> restrictedAsked = new java.util.ArrayList<>();
        senderForNext = session;
        featuresForNext = new NativeInboxView.Features() {
            public void avatar(TextView view, String id) {}
            public void headerAvatar(TextView view, String id) { shown[0]=id; }
            public void invalidateAvatars() { state[1]++; }
            @Override public boolean retryPictures() { boolean had = failed[0]; failed[0] = false; return had; }
            public void openMedia(NativeInbox.Message row) {}
            public void pick(String thread, NativeSendBar bar) {}
            public int accent(String thread) { return state[0]; }
            public void details(String thread, Runnable refresh, Runnable search) {}
            public void dispose() {}
            @Override public void restrictedLine(String thread, LinearLayout column, Runnable refresh) {
                restrictedAsked.add(thread);
            }
        };
        try (Inbox h = new Inbox()) {
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            session.checks.remove(0).accept(Kind.ENCRYPTED);
            check(restrictedAsked.equals(java.util.Collections.singletonList(SECOND.threadId)),
                    "the open chat's restricted line is asked for once, where it can be written in");
            LinearLayout root = (LinearLayout) part(h.rootView, 7);
            EditText input = (EditText)((LinearLayout) root.getChildAt(1)).getChildAt(4);
            input.setText("local typing");
            input.setSelection(2,7);
            int reads = h.reads;
            state[0] = 0xff119966;
            shown[0] = null;
            h.view.refreshAppearance();
            h.drain();
            check(state[1]==1 && SECOND.threadId.equals(shown[0]), "refresh current header picture");
            check(h.adapter.accent==state[0] && h.back.getCurrentTextColor()==Palette.LIGHT.legible(state[0]),
                    "live theme updates bubble and actions");
            check(h.reads==reads && h.worker.isEmpty() && session.checks.isEmpty(), "no new history or route check");
            check("local typing".contentEquals(input.getText()) && input.getSelectionStart()==2 && input.getSelectionEnd()==7,
                    "presentation changes preserve text and selection");
            int drawn = h.adapter.redraws;
            h.view.refreshPictures();
            check(h.adapter.redraws == drawn, "nothing failed, nothing is drawn again");
            failed[0] = true;
            h.view.refreshPictures();
            check(h.adapter.redraws == drawn + 1 && h.reads == reads, "pictures that failed are asked for again once connected");
        } finally {
            senderForNext = null;
            featuresForNext = null;
        }
    }

    private static void paletteFollowsTheFeatures() {
        try (Inbox h = new Inbox()) {
            check(h.adapter.palette == Palette.LIGHT && h.title.getCurrentTextColor() == Palette.LIGHT.ink
                    && h.banner.getCurrentTextColor() == Palette.LIGHT.banner, "no features means the light palette");
        }
        featuresForNext = themed(Palette.DARK, 0xff7436c9);
        try (Inbox h = new Inbox()) {
            featuresForNext = null;
            check(h.adapter.palette == Palette.DARK, "the adapter gets the dark palette");
            check(h.title.getCurrentTextColor() == Palette.DARK.ink, "heading uses the dark ink");
            check(h.banner.getCurrentTextColor() == Palette.DARK.banner, "banner uses the dark banner color");
            check(h.search.getCurrentTextColor() == Palette.DARK.ink, "search text uses the dark ink");
            check(h.adapter.accent == 0xff7436c9, "the bubble color comes from the features");
        } finally {
            featuresForNext = null;
        }
        // A chat color too dark to read as text on the dark background is lightened for text, not for the bubble.
        featuresForNext = themed(Palette.DARK, 0xff0a0a30);
        try (Inbox h = new Inbox()) {
            featuresForNext = null;
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            check(h.adapter.accent == 0xff0a0a30, "the bubble keeps the chat color");
            check(h.back.getCurrentTextColor() == Palette.DARK.legible(0xff0a0a30)
                    && Palette.contrast(h.back.getCurrentTextColor(), Palette.DARK.background) >= 4.5,
                    "header buttons stay legible on the dark background");
        } finally {
            featuresForNext = null;
        }
    }

    /** Attachment rows hand their picture view to the features hook and keep the bubble for captions only. */
    private static void attachmentPreviews() {
        final java.util.List<String> opened = new java.util.ArrayList<>();
        NativeInboxAdapter adapter = new NativeInboxAdapter(new Context(), 1f, m -> { }, p -> { }, m -> { }, r -> { });
        adapter.features = new NativeInboxView.Features() {
            @Override public void avatar(TextView view, String thread) { }
            @Override public void openMedia(NativeInbox.Message row) { opened.add(row.id); }
            @Override public boolean canForward(NativeInbox.Message row) { return "keyed".equals(row.id); }
            @Override public void forward(NativeInbox.Message row) { opened.add("forward-" + row.id); }
            @Override public void pick(String thread, NativeSendBar bar) { }
            @Override public int accent(String thread) { return 0; }
            @Override public void details(String thread, Runnable refresh, Runnable search) { }
            @Override public void dispose() { }
            @Override public void showReactions(NativeInbox.Message row) { opened.add("reactions-" + row.id); }
            @Override public long mediaStamp(NativeInbox.Message row) {
                return "album".equals(row.id) ? (123L << 6) | 3 : 0;
            }
            @Override public boolean preview(ImageView view, NativeInbox.Message row, int maxWidthPx, long stamp) {
                if (row.kind != NativeInbox.KIND_IMAGE && row.kind != NativeInbox.KIND_STICKER && row.kind != NativeInbox.KIND_VIDEO) { view.setTag(null); return false; }
                view.setTag(row.id);
                view.setVisibility(View.VISIBLE);
                return true;
            }
        };
        java.util.List<NativeInbox.Message> rows = new java.util.ArrayList<>();
        int[] kinds = {NativeInbox.KIND_IMAGE, NativeInbox.KIND_IMAGE, NativeInbox.KIND_STICKER, NativeInbox.KIND_DOCUMENT,
                NativeInbox.KIND_TEXT};
        String[] bodies = {"", "a caption", "", "", "plain"};
        for (int i = 0; i < kinds.length; i++) {
            rows.add(new NativeInbox.Message("m" + i, "t", "s", bodies[i], 1000L * (i + 1), null, null, null, false, -1,
                    null, false, kinds[i], false, false, null));
        }
        adapter.submit(NativeInboxController.Screen.HISTORY, rows, null, java.util.Collections.<NativeInboxCompose.Pending>emptyList());
        LinearLayout bare = (LinearLayout) adapter.getView(4, null, null);
        ImageView picture = (ImageView) bare.getChildAt(3);
        TextView bubble = (TextView) bare.getChildAt(4);
        check("m0".equals(picture.getTag()) && picture.getVisibility() == View.VISIBLE
                && bubble.getVisibility() == View.GONE, "a photo without caption shows only its picture");
        check(picture.getContentDescription().toString().contains("Photo")
                && picture.getContentDescription().toString().contains("Tap to open"), "picture is labelled");
        picture.performClick();
        check(opened.equals(java.util.Collections.singletonList("m0")), "tapping the picture opens that attachment");
        ((NativeInboxAdapter.PreviewImage)picture).unavailable();
        check(picture.getVisibility()==View.GONE && bubble.getVisibility()==View.VISIBLE
                && bubble.getText().toString().contains("Photo\nTap to open"),"a failed picture becomes a compact text action");
        LinearLayout captioned = (LinearLayout) adapter.getView(3, bare, null);
        check(captioned == bare && "m1".equals(picture.getTag()) && bubble.getVisibility() == View.VISIBLE
                && "a caption".contentEquals(bubble.getText()), "a caption stays in the bubble beside the picture");
        adapter.getView(2, bare, null);
        check("m2".equals(picture.getTag()) && bubble.getVisibility() == View.GONE, "a sticker draws no bubble");
        adapter.getView(1, bare, null);
        check(picture.getTag() == null && picture.getVisibility() == View.GONE && bubble.getVisibility() == View.VISIBLE
                && bubble.getText().toString().contains("Tap to open"), "a document keeps the text row and clears the picture");
        picture.performClick();
        check(opened.size() == 1, "a recycled row no longer opens the previous attachment");
        adapter.getView(0, bare, null);
        check(picture.getTag() == null && picture.getVisibility() == View.GONE && "plain".contentEquals(bubble.getText()),
                "text clears the picture");
        // Only a picture that may be forwarded has the key, and a used row drops it.
        NativeInbox.Message keyed = new NativeInbox.Message("keyed", "t", "s", "", 100L,
                null, null, null, false, -1, null, false, NativeInbox.KIND_IMAGE, false, false, null);
        adapter.submit(NativeInboxController.Screen.HISTORY, Arrays.asList(keyed, rows.get(4)), null,
                java.util.Collections.<NativeInboxCompose.Pending>emptyList());
        LinearLayout beside = (LinearLayout) adapter.getView(1, null, null);
        TextView key = (TextView) beside.getChildAt(beside.getChildCount() - 1);
        check("Forward".contentEquals(key.getContentDescription()) && key.getVisibility() == View.VISIBLE, "a forward key");
        opened.clear();
        key.performClick();
        check(opened.equals(java.util.Collections.singletonList("forward-keyed")), "forwards that picture " + opened);
        adapter.getView(0, beside, null);
        check(key.getVisibility() == View.GONE, "text has none");
        // A link's card has it as well.
        NativeInbox.Message link = new NativeInbox.Message("keyed", "t", "s", "", 100L,
                null, null, null, false, -1, null, false, NativeInbox.KIND_TEXT, false, false, null);
        link.card = new LinkCard("t", "", "https://example.org/", "example.org", false, 1, false);
        adapter.submit(NativeInboxController.Screen.HISTORY, Arrays.asList(link, rows.get(4)), null,
                java.util.Collections.<NativeInboxCompose.Pending>emptyList());
        adapter.getView(1, beside, null);
        check(key.getVisibility() == View.VISIBLE, "a card's forward key");
        adapter.getView(0, beside, null);
        check(key.getVisibility() == View.GONE, "and text again none");
        opened.set(0, "m0");
        NativeInbox.Message multiple = new NativeInbox.Message("album", "t", "s", "A day out", 100L,
                null, null, null, false, -1, null, false, NativeInbox.KIND_IMAGE, false, false, null);
        NativeInbox.Message placeholder = new NativeInbox.Message("unavailable", "t", "s", "", 100L,
                null, null, null, false, -1, null, false, NativeInbox.KIND_OTHER, false, false, null);
        adapter.submit(NativeInboxController.Screen.HISTORY, Arrays.asList(multiple, placeholder), null,
                java.util.Collections.<NativeInboxCompose.Pending>emptyList());
        adapter.getView(1, bare, null);
        check(bubble.getVisibility() == View.VISIBLE && bubble.getText().toString().contains("A day out\n3 attachments")
                && picture.getContentDescription().toString().contains("3 attachments"), "file count with caption and accessible preview");
        bubble.performClick();
        picture.performClick();
        check(opened.equals(Arrays.asList("m0", "album", "album")), "photo and caption open the same album");
        adapter.getView(0, bare, null);
        check(!bubble.getText().toString().contains("Tap to open") && !bubble.getText().toString().contains("3 attachments")
                && picture.getVisibility() == View.GONE, "unavailable placeholder clears the previous album");
        bubble.performClick();
        check(opened.size() == 3, "unavailable attachment never tries to load");
        NativeInbox.Message reacted = new NativeInbox.Message("reacted", "t", "s", "Test", 100L,
                null, null, null, false, -1, null, false, NativeInbox.KIND_TEXT, false, false, "😂 3", null, false, "😂");
        adapter.submit(NativeInboxController.Screen.HISTORY, Arrays.asList(reacted, placeholder), null,
                java.util.Collections.<NativeInboxCompose.Pending>emptyList());
        adapter.getView(1, bare, null);
        TextView summary = pill(bare);
        check(summary.getContentDescription().toString().contains("You reacted 😂") && summary.performClick()
                && opened.get(3).equals("reactions-reacted"), "inspect received reactions independently of sending");
        adapter.getView(0, bare, null);
        summary.performClick();
        check(opened.size() == 4 && summary.getContentDescription() == null, "recycled summary drops its old action");
        // Without the hook (no features) attachments keep the text row.
        NativeInboxAdapter plain = new NativeInboxAdapter(new Context(), 1f, m -> { }, p -> { }, m -> { }, r -> { });
        plain.submit(NativeInboxController.Screen.HISTORY, rows, null, java.util.Collections.<NativeInboxCompose.Pending>emptyList());
        LinearLayout text = (LinearLayout) plain.getView(4, null, null);
        check(text.getChildAt(3).getVisibility() == View.GONE, "no picture without features");
    }

    public static void main(String[] args) {
        headingTimes();
        paletteFollowsTheFeatures();
        appearanceRefreshKeepsTheOpenEditor();
        latestConversationHeadingWins();
        aChatOpenedBeforeItsRowFollowsIt();
        attachmentPreviews();
        signedInRows();
        howFarOurNewestMessageGot();
        chatWithYourselfIsNamedAfterYou();
        chatHeaderShowsInitialAndStatus();
        draftsStayInTheirChat();
        twoScreensOneDraft();
        leavingAScreenWritesTheSendBox();
        signedInDraftPersistence();
        signedInQuickEmoji();
        signedInReconnection();
        signedInSendRecreation();
        signedInDraftRows();
        sendBarInEncryptedChat();
        mentionsInSendBar();
        editModeInSendBar();
        quotedSend();
        savedReplyNavigation();
        eventLines();
        callCards();
        signedInReadActivity();
        messageActions();
        backClosesThePanelFirst();
        linkCards();
        olderMessagesLoadWhileScrolling();
        restoredMessagesLoadInAnEncryptedChat();
        holesFillBeforeTheyAreReached();
        newMessagesKeepTheReadersPlace();
        olderChatsLoadWhileScrolling();
        newMessageButton();
        folderListsFromMenu();
        tabsAndMenu();
        accountsInMenu();
        heldChatOffersItsChoices();
        holdingAChatOpensItsOptions();
        signedInChatSearch();
        signedInListHeader();
        signedInListSaysWhoIsBeingTyped();
        signedInListShowsAndClearsUnreadMarks();
        aChatOpensWithItsHead();
        signedInUnreadChats();
        messageSearchFromTheSearchBox();
        chatDetailsFromTheChat();
        signedInServerSearch();
        searchOfAllChats();
        signedInSwipesAndPicker();
        MessageOverlayViewTest.run();
        editUnsendOwnMessage();
        confirmPlainUnsend();
        findWithDraft(false);
        findWithDraft(true);
        findFailureAndBack();
        receivedChoices();
        activityScope();
        groupedMessages();
        chronologicalViewport();
        rowGrowsAtTheEnd();
        composeAndRecreate();
        replyAndRecreate();
        followQuotedSource();
        replyFromContext(false, false);
        replyFromContext(true, true);
        leaveBeforeReplyLoads();
        localPreviews();
        saveDuringRemoval(false);
        saveDuringRemoval(true);
        delayedRetry(false);
        delayedRetry(true);
        for (boolean rotate : new boolean[] {false, true}) {
            reopenPosition(2, 0, rotate, false);
            reopenPosition(2, -9, rotate, false);
            reopenPosition(3, 0, rotate, false);
            reopenPosition(2, -20, rotate, true);
            reopenPosition(1, 0, rotate, false);
            reopenPosition(1, -13, rotate, false);
            reopenPosition(1, -13, rotate, true);
            reopenPosition(0, 0, rotate, false);
        }
        composeFailures();
        updatesAtHead();
        rebindDuringEdit();
        hiddenFilterDuringRefresh();
        updatesWhileReading();
        recreateDuringNewerRead();
        recreateDuringOlderRead();
        rotationKeepsVisibleMatch(false);
        rotationKeepsVisibleMatch(true);
        newerHistoryAndReturnToMatch();
        recreateBeforeIdenticalSearchRenders();
        searchAndOpenExactMessage();
        editedUnsentAttachmentsAndReactions();
        staleSearchAndInvalidText();
        failuresAndEmptyResults();
        backDuringRead();
        rowsNavigationAndRecreation();
        queryAndPagingRaces();
        System.out.println("NativeInboxViewTest: " + assertions + " assertions passed");
    }

    private static void backClosesThePanelFirst() {
        ScriptedSender session = new ScriptedSender();
        senderForNext = session;
        featuresForNext = new NativeInboxView.Features() {
            private final ComposerPanel.Host screen = new ComposerTest.Screen();
            public ComposerPanel.Host panelHost() { return screen; }
            public void avatar(TextView view, String thread) {}
            public void openMedia(NativeInbox.Message row) {}
            public void pick(String thread, NativeSendBar bar) {}
            public int accent(String thread) { return Palette.LIGHT.outgoing; }
            public void details(String thread, Runnable refresh, Runnable search) {}
            public void dispose() {}
        };
        try (Inbox h = new Inbox()) {
            senderForNext = null;
            featuresForNext = null;
            h.complete(null, null, page(null, SECOND, FIRST));
            h.row(0, null).performClick();
            h.drain();
            h.complete(SECOND.threadId, null, page(HISTORY, SECOND, OLDER));
            session.checks.remove(0).accept(Kind.ENCRYPTED);
            LinearLayout bar = (LinearLayout) part(h.rootView, 7);
            ((LinearLayout) bar.getChildAt(1)).getChildAt(5).performClick();
            View panel = bar.getChildAt(2);
            check(panel.getVisibility() == View.VISIBLE, "the panel is open");
            ((TextView) h.row(0, null).getChildAt(4)).performLongClick();
            check(h.overlay() != null && bar.getVisibility() == View.INVISIBLE && panel.getVisibility() == View.VISIBLE,
                    "a held message hides the composer and keeps the panel's room, so the list stays put");
            h.view.back();
            h.drain();
            check(h.overlay() == null && bar.getVisibility() == View.VISIBLE && panel.getVisibility() == View.VISIBLE,
                    "back lets go of the message first");
            h.view.back();
            h.drain();
            check(panel.getVisibility() == View.GONE && bar.getVisibility() == View.VISIBLE, "back closes the panel, not the chat");
            h.view.back();
            h.drain();
            check(bar.getVisibility() == View.GONE, "the next back leaves the chat");
        }
    }
}
