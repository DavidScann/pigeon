package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Executor;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ScheduledThreadPoolExecutor;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;

/** Deterministic host regressions for the offline inbox controller lifecycle. */
public final class NativeInboxControllerTest {
    private static int assertions;

    private static final class Read {
        final boolean history;
        final String path;
        final String account;
        final String threadId;
        final String cursor;
        final String query, messageId;
        final int limit;

        Read(boolean history, String path, String account, String threadId, String cursor, int limit) {
            this(history, path, account, threadId, cursor, limit, null, null);
        }

        Read(boolean history, String path, String account, String threadId, String cursor, int limit,
                String query, String messageId) {
            this.history = history;
            this.path = path;
            this.account = account;
            this.threadId = threadId;
            this.cursor = cursor;
            this.limit = limit;
            this.query = query;
            this.messageId = messageId;
        }
    }

    private static final class FakeReader implements NativeInboxController.Reader {
        boolean filter, live;
        @Override public boolean readOnly() { return live; }
        @Override public boolean searchesChats() { return filter; }
        @Override public CompletableFuture<NativeInbox.Page> searchChats(
                String path, String account, String query, String cursor, int limit) {
            return searchMessages(path, account, query, cursor, limit);
        }
        NativeInboxCompose.Store drafts;
        @Override public NativeInboxCompose.Store compose(String path, String account, String thread, Executor ui) {
            return drafts;
        }
        NativeInboxActivity.Store actions;
        @Override public NativeInboxActivity.Store activity(String path, String account, Executor ui) {
            return actions;
        }
        final BlockingQueue<Read> reads = new LinkedBlockingQueue<Read>();
        final BlockingQueue<CompletableFuture<NativeInbox.Page>> threadReplies =
                new LinkedBlockingQueue<CompletableFuture<NativeInbox.Page>>();
        final BlockingQueue<CompletableFuture<NativeInbox.Page>> historyReplies =
                new LinkedBlockingQueue<CompletableFuture<NativeInbox.Page>>();
        final BlockingQueue<CompletableFuture<NativeInbox.Page>> searchReplies =
                new LinkedBlockingQueue<>();
        int newerReads;

        @Override public CompletableFuture<NativeInbox.Page> readNewerHistory(
                String path, String account, String threadId, String cursor, int limit) {
            newerReads++;
            reads.add(new Read(true, path, account, threadId, cursor, limit));
            return historyReplies.poll();
        }

        @Override public CompletableFuture<NativeInbox.Page> searchMessages(
                String path, String account, String query, String cursor, int limit) {
            reads.add(new Read(false, path, account, null, cursor, limit, query, null));
            return searchReplies.poll();
        }

        @Override public CompletableFuture<NativeInbox.Page> searchThread(String path, String account,
                String thread, String query, String cursor, int limit) {
            reads.add(new Read(false, path, account, thread, cursor, limit, query, null));
            return searchReplies.poll();
        }

        @Override public CompletableFuture<NativeInbox.Page> readFromMessage(
                String path, String account, String threadId, String id, int limit) {
            reads.add(new Read(true, path, account, threadId, null, limit, null, id));
            return historyReplies.poll();
        }

        @Override
        public java.util.concurrent.Future<NativeInbox.Page> readThreads(
                String path, String account, String cursor, int limit) {
            CompletableFuture<NativeInbox.Page> reply = threadReplies.poll();
            reads.add(new Read(false, path, account, null, cursor, limit));
            return reply;
        }

        @Override
        public java.util.concurrent.Future<NativeInbox.Page> readHistory(
                String path, String account, String threadId, String cursor, int limit) {
            CompletableFuture<NativeInbox.Page> reply = historyReplies.poll();
            reads.add(new Read(true, path, account, threadId, cursor, limit));
            return reply;
        }
    }

    private static final class QueueExecutor implements Executor {
        private final BlockingQueue<Runnable> tasks = new LinkedBlockingQueue<Runnable>();

        @Override
        public void execute(Runnable task) {
            tasks.add(task);
        }

        void runNext() throws InterruptedException {
            Runnable task = tasks.poll(5, TimeUnit.SECONDS);
            check(task != null, "UI task was posted");
            task.run();
        }

        void drain() {
            Runnable task;
            while ((task = tasks.poll()) != null) task.run();
        }

        void pumpUntil(NativeInboxController controller, StateCheck checkState) throws Exception {
            long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(5);
            while (System.nanoTime() < deadline) {
                Runnable task = tasks.poll(25, TimeUnit.MILLISECONDS);
                if (task != null) task.run();
                if (checkState.matches(controller.state())) return;
            }
            NativeInboxController.State state = controller.state();
            throw new AssertionError("controller state did not reach expected condition: screen="
                    + state.screen + " threadsLoaded=" + state.threads.loaded
                    + " historyLoaded=" + state.history.loaded + " loading=" + state.loading
                    + " threadsError=" + state.threads.error + " historyError=" + state.history.error
                    + " threads=" + state.threads.rows.size() + " history=" + state.history.rows.size());
        }
    }

    private interface StateCheck {
        boolean matches(NativeInboxController.State state);
    }

    private static final class Harness implements AutoCloseable {
        final FakeReader reader = new FakeReader();
        final QueueExecutor ui = new QueueExecutor();
        final ExecutorService worker = Executors.newFixedThreadPool(2);
        final List<NativeInboxController.State> delivered = Collections.synchronizedList(
                new ArrayList<NativeInboxController.State>());
        final List<Thread> deliveryThreads = Collections.synchronizedList(new ArrayList<Thread>());
        final NativeInboxController controller;

        CompletableFuture<NativeInbox.Page> threadReply() {
            CompletableFuture<NativeInbox.Page> reply = new CompletableFuture<NativeInbox.Page>();
            reader.threadReplies.add(reply);
            return reply;
        }

        CompletableFuture<NativeInbox.Page> historyReply() {
            CompletableFuture<NativeInbox.Page> reply = new CompletableFuture<NativeInbox.Page>();
            reader.historyReplies.add(reply);
            return reply;
        }

        Harness(String path, String account) {
            controller = new NativeInboxController(path, account, reader, worker, ui, 32,
                    state -> {
                        delivered.add(state);
                        deliveryThreads.add(Thread.currentThread());
                    });
        }

        Read awaitRead(boolean history) throws Exception {
            long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(5);
            while (System.nanoTime() < deadline) {
                Read read = reader.reads.poll(50, TimeUnit.MILLISECONDS);
                if (read != null) {
                    if (read.history == history) return read;
                    throw new AssertionError("unexpected reader operation");
                }
            }
            throw new AssertionError("reader operation was not scheduled");
        }

        @Override
        public void close() {
            controller.close();
            worker.shutdownNow();
            try {
                worker.awaitTermination(2, TimeUnit.SECONDS);
            } catch (InterruptedException interrupted) {
                Thread.currentThread().interrupt();
            }
            ui.drain();
        }
    }

    public static void main(String[] args) throws Exception {
        typedChatQueriesCancelEarlierTimers();
        quotedSourceNavigation();
        searchOneThread();
        activityLifecycle();
        pagingKeepsCursorsAndValuesExact();
        navigationRestoresCachedPagesAndViewport();
        changedQueryAndBindingRejectOldCompletions();
        typedFailuresAndCloseAreExplicit();
        changedQueryResumesPendingHistory();
        retiredCallbacksAndDuplicatePagesAreIgnored();
        searchRetainsPagesAndExactAnchors();
        historyPagesInBothDirections();
        retiredNewerReadsCannotReturn();
        retiredSearchAndHistoryCannotReturn();
        recreationPreservesPendingWork();
        liveHistoryRecoversOnCommit();
        insertsRespectSnapshotAndBinding();
        insertsDuringNavigationAndRecreation();
        closeDoesNotJoinItsWorker();
        System.out.println("NativeInboxControllerTest: " + assertions + " assertions passed");
    }

    private static void typedChatQueriesCancelEarlierTimers() throws Exception {
        FakeReader reader = new FakeReader();
        reader.filter = true;
        ScheduledThreadPoolExecutor worker = new ScheduledThreadPoolExecutor(1);
        worker.setRemoveOnCancelPolicy(true);
        QueueExecutor ui = new QueueExecutor();
        java.util.concurrent.CountDownLatch hold = new java.util.concurrent.CountDownLatch(1);
        worker.execute(() -> {
            try { hold.await(); } catch (InterruptedException closed) { Thread.currentThread().interrupt(); }
        });
        try (NativeInboxController controller = new NativeInboxController("db", "owner", reader, worker, ui, 25, null)) {
            for (String query : new String[]{"a","ab","abc","abc ","abc 🚲"}) controller.setQuery(query);
            check(worker.getQueue().size()==1 && reader.reads.isEmpty(),"one delayed chat search");
            reader.searchReplies.add(CompletableFuture.completedFuture(page(Collections.singletonList(HIT),null)));
            hold.countDown();
            ui.pumpUntil(controller,state -> state.threads.loaded);
            Read search=reader.reads.remove();
            check("abc 🚲".equals(search.query) && reader.reads.isEmpty() && controller.state().threads.rows.get(0)==HIT,
                    "only the current query reads and publishes");
            controller.setQuery("retired");
            reader.threadReplies.add(CompletableFuture.completedFuture(page(Collections.singletonList(OTHER),null)));
            controller.setQuery("");
            ui.pumpUntil(controller,state -> state.threads.loaded);
            check(reader.reads.remove().query==null && reader.reads.isEmpty() && worker.getQueue().isEmpty(),
                    "empty query retires timer and reads unfiltered heads");
            controller.setQuery("closed");
        } finally {
            hold.countDown();
            check(worker.getQueue().isEmpty(),"close releases scheduled work");
            worker.shutdownNow();
        }
    }

    private static void searchOneThread() {
        FakeReader reader = new FakeReader();
        QueueExecutor ui = new QueueExecutor();
        NativeInbox.Page heads = page(Collections.singletonList(HIT), "threads");
        NativeInbox.Page conversation = page(java.util.Arrays.asList(HIT, OTHER), "more history");
        NativeInbox.Page hits = page(Collections.singletonList(OTHER), "more results");
        NativeInbox.Message outside = message("different", "another", "sender", "two", 3);
        reader.threadReplies.add(CompletableFuture.completedFuture(heads));
        reader.historyReplies.add(CompletableFuture.completedFuture(conversation));
        NativeInboxController.SavedState saved;
        NativeInboxController.Pane original;
        NativeInboxController.HistoryPosition anchor = new NativeInboxController.HistoryPosition(null, 1, -17);
        String query = "  two 🙂 ";
        try (NativeInboxController first = new NativeInboxController("db", "owner", reader,
                Runnable::run, ui, 2, null)) {
            first.start();
            ui.drain();
            NativeInboxController.State threads = first.state();
            first.findInConversation(threads);
            check(first.state() == threads, "Find unavailable outside history");
            first.openThread(HIT.threadId);
            first.findInConversation(first.state());
            check(first.state().screen == NativeInboxController.Screen.HISTORY,
                    "wait for the first verified history page");
            ui.drain();
            first.findInConversation(threads);
            check(first.state().screen == NativeInboxController.Screen.HISTORY, "ignore a retired route");
            original = first.state().history;
            first.saveHistoryPosition(first.state(), anchor);
            first.findInConversation(first.state());
            check(first.state().searchThreadId.equals(HIT.threadId) && !first.state().submitted
                    && first.state().messageQuery.isEmpty(), "new thread search starts empty");
            reader.reads.clear();
            reader.searchReplies.add(CompletableFuture.completedFuture(hits));
            first.setMessageQuery(query);
            first.submitSearch();
            Read request = reader.reads.remove();
            check(HIT.threadId.equals(request.threadId) && query.equals(request.query)
                    && request.cursor == null, "first request preserves scope and raw query");
            saved = first.saveState();
        }
        reader.searchReplies.add(CompletableFuture.completedFuture(hits));
        try (NativeInboxController next = new NativeInboxController("db", "owner", reader,
                Runnable::run, ui, 2, null)) {
            check(next.restoreState(saved), "restore pending first thread search");
            ui.drain();
            check(reader.reads.remove().threadId.equals(HIT.threadId) && next.state().results.rows.size() == 1,
                    "only the restored request committed");
            reader.searchReplies.add(CompletableFuture.completedFuture(page(Collections.singletonList(outside), null)));
            next.loadMore(NativeInboxController.Screen.SEARCH);
            ui.drain();
            Read continuation = reader.reads.remove();
            check(continuation.query.equals(query) && continuation.threadId.equals(HIT.threadId)
                    && continuation.cursor.equals("more results"), "continued with original scope");
            check(next.state().results.error == NativeInbox.Error.READ_FAILED && next.state().results.rows.size() == 1,
                    "foreign result cannot enter a scoped pane");
            next.openResult(outside);
            check(next.state().screen == NativeInboxController.Screen.SEARCH, "foreign result cannot navigate");
            reader.searchReplies.add(CompletableFuture.completedFuture(page(Collections.singletonList(HIT), null)));
            next.retry();
            next.back();
            ui.drain();
            check(next.state().screen == NativeInboxController.Screen.HISTORY && next.state().history == original
                    && next.historyPosition(next.state()) == anchor && next.state().searchThreadId == null,
                    "Back restores exact history even when a completion is queued");
            next.findInConversation(next.state());
            next.setMessageQuery(query);
            saved = next.saveState();
            reader.threadReplies.add(CompletableFuture.completedFuture(page(Collections.singletonList(outside), null)));
            next.setBinding("db", "other");
            ui.drain();
            check(!next.restoreState(saved) && next.state().searchThreadId == null && next.state().messageQuery.isEmpty()
                    && next.state().history.rows.isEmpty(), "rebinding discards both search contexts");
        }
    }

    private static void activityLifecycle() {
        for (int phase = 0; phase < 3; phase++) {
            FakeReader reader = new FakeReader();
            List<java.util.function.Consumer<NativeInboxActivity.Result>> replies = new ArrayList<>();
            reader.actions = (row, choice, completion) -> replies.add(completion);
            reader.threadReplies.add(CompletableFuture.completedFuture(page(Collections.singletonList(HIT), "more")));
            reader.historyReplies.add(CompletableFuture.completedFuture(page(java.util.Arrays.asList(HIT, OTHER), null)));
            NativeInboxController.SavedState saved;
            NativeInboxActivity.Result marked = new NativeInboxActivity.Result(NativeInboxActivity.OK,
                    new NativeInbox.Activity(0, 0, 1, NativeInbox.Activity.UNREAD));
            try (NativeInboxController first = new NativeInboxController("local", "owner", reader,
                    Runnable::run, Runnable::run, 5, null)) {
                first.start();
                NativeInboxController.State visible = first.state();
                check(!first.changeActivity(visible, HIT, 2) && !first.changeActivity(visible, OTHER, 8),
                        "reject reactions and unbound rows on thread list");
                check(first.changeActivity(visible, HIT, NativeInboxActivity.MARK_UNREAD)
                        && first.state().savingActivity, "mark head pending");
                check(!first.changeActivity(first.state(), HIT, NativeInboxActivity.MARK_UNREAD)
                        && replies.size() == 1, "single outstanding write");
                saved = first.saveState();
                if (phase == 0) replies.get(0).accept(marked);
            }
            if (phase == 1) replies.get(0).accept(marked);
            try (NativeInboxController next = new NativeInboxController("local", "owner", reader,
                    Runnable::run, Runnable::run, 5, null)) {
                check(next.restoreState(saved), "restore in-flight marker");
                if (phase == 2) replies.get(0).accept(marked);
                NativeInbox.Message head = next.state().threads.rows.get(0);
                check(!next.state().savingActivity && head != HIT && head.activity.read == NativeInbox.Activity.UNREAD
                        && HIT.activity.read == NativeInbox.Activity.UNKNOWN && "more".equals(next.state().threads.nextCursor),
                        "immutable head receives marker on both sides of rotation");
                check(!next.changeActivity(next.state(), HIT, 7), "retired row cannot act");
                next.openThread(HIT.threadId);
                NativeInboxController.State state = next.state();
                check(!next.changeActivity(state, OTHER, 7) && !next.changeActivity(state, HIT, 8),
                        "never mark an older row or mark unread in history");
                check(next.changeActivity(state, HIT, 1), "history reaction");
                next.back();
                replies.get(1).accept(new NativeInboxActivity.Result(NativeInboxActivity.CONFLICT,
                        new NativeInbox.Activity(3, 5, 0, 0)));
                NativeInboxController.State conflict = next.state();
                check(conflict.activityStatus == NativeInboxActivity.CONFLICT
                        && conflict.history.rows.get(0).activity.reaction == 5
                        && conflict.threads.rows.get(0).activity.reaction == 5
                        && conflict.threads.rows.get(0).activity.read == NativeInbox.Activity.UNREAD,
                        "late conflict after Back updates exact cached rows independently");
                replies.get(1).accept(marked);
                check(next.state() == conflict, "duplicate completion ignored");
                check(next.changeActivity(conflict, conflict.threads.rows.get(0), 7), "fresh tap can act");
                reader.threadReplies.add(CompletableFuture.completedFuture(page(Collections.singletonList(HIT), null)));
                next.setBinding("local", "another");
                NativeInboxController.State rebound = next.state();
                replies.get(2).accept(marked);
                check(next.state() == rebound && !rebound.savingActivity && rebound.threads.rows.get(0) == HIT
                        && !next.restoreState(saved), "retired write cannot leak across owners");
            }
        }
    }

    private static void pagingKeepsCursorsAndValuesExact() throws Exception {
        Harness h = new Harness("/local/inbox.sqlite", "acct:7");
        try {
            CompletableFuture<NativeInbox.Page> firstThreads = h.threadReply();
            h.controller.start();
            Read first = h.awaitRead(false);
            equal("/local/inbox.sqlite", first.path, "thread read receives explicit path");
            equal("acct:7", first.account, "thread read receives explicit local account");
            equal(null, first.cursor, "initial thread read uses no cursor");
            equal(32, first.limit, "configured bounded page size is forwarded unchanged");
            h.ui.runNext();
            check(h.deliveryThreads.get(0) == Thread.currentThread(), "state is delivered by UI executor");

            String threadCursor = " opaque:thread\n🙂 ";
            NativeInbox.Message thread = message("mid:01🙂", "thread:opaque/7", "sender:007",
                    "  hello\n🙂 e\u0301  ", 1700000000123L);
            firstThreads.complete(page(Collections.singletonList(thread), threadCursor));
            h.ui.pumpUntil(h.controller, state -> state.threads.loaded);
            NativeInboxController.State threads = h.controller.state();
            equal("mid:01🙂", threads.threads.rows.get(0).id, "opaque message id is exact");
            equal("thread:opaque/7", threads.threads.rows.get(0).threadId, "opaque thread id is exact");
            equal("sender:007", threads.threads.rows.get(0).senderId, "opaque sender id is exact");
            equal("  hello\n🙂 e\u0301  ", threads.threads.rows.get(0).body, "body preserves Unicode and whitespace");
            equal(1700000000123L, threads.threads.rows.get(0).timestampMs, "timestamp is unchanged");
            equal(threadCursor, threads.threads.nextCursor, "thread cursor is opaque state");

            CompletableFuture<NativeInbox.Page> secondThreads = h.threadReply();
            h.controller.loadMoreThreads();
            Read nextThreadPage = h.awaitRead(false);
            equal(threadCursor, nextThreadPage.cursor, "continuation sends the cursor verbatim");
            NativeInbox.Message second = message("mid:02", "thread:second", "sender:8", "second", 9L);
            secondThreads.complete(page(Collections.singletonList(second), null));
            h.ui.pumpUntil(h.controller, state -> state.threads.rows.size() == 2 && !state.loading);
            equal("mid:02", h.controller.state().threads.rows.get(1).id, "next thread page appends in source order");

            String historyCursor = "\u0000history::next " + "🧵";
            CompletableFuture<NativeInbox.Page> firstHistory = h.historyReply();
            h.controller.openThread("thread:opaque/7");
            Read history = h.awaitRead(true);
            equal("/local/inbox.sqlite", history.path, "history receives explicit path");
            equal("acct:7", history.account, "history receives explicit local account");
            equal("thread:opaque/7", history.threadId, "history receives selected opaque id");
            equal(null, history.cursor, "initial history read uses no cursor");
            firstHistory.complete(page(Collections.singletonList(thread), historyCursor));
            h.ui.pumpUntil(h.controller, state -> state.history.loaded);

            CompletableFuture<NativeInbox.Page> secondHistory = h.historyReply();
            h.controller.loadMoreHistory();
            Read nextHistory = h.awaitRead(true);
            equal(historyCursor, nextHistory.cursor, "history cursor is passed back unchanged");
            secondHistory.complete(page(Collections.singletonList(second), null));
            h.ui.pumpUntil(h.controller, state -> state.history.rows.size() == 2 && !state.loading);
            equal(2, h.controller.state().history.rows.size(), "history pages accumulate separately");
        } finally {
            h.close();
        }
    }

    private static void navigationRestoresCachedPagesAndViewport() throws Exception {
        Harness h = new Harness("/local/reopen.sqlite", "local:account");
        try {
            CompletableFuture<NativeInbox.Page> firstThreads = h.threadReply();
            h.controller.start();
            h.awaitRead(false);
            firstThreads.complete(page(Collections.singletonList(
                    message("thread-head", "opaque:thread/1", "sender", "latest", 10L)), "next/threads"));
            h.ui.pumpUntil(h.controller, state -> state.threads.loaded);
            CompletableFuture<NativeInbox.Page> searchedThreads = h.threadReply();
            h.controller.setQuery(" opaque search ");
            Read refreshed = h.awaitRead(false);
            equal(null, refreshed.cursor, "query change starts a fresh thread view");
            searchedThreads.complete(page(Collections.singletonList(
                    message("id", "opaque:thread/1", "sender", "opaque search hit", 11L)), "opaque/cursor"));
            h.ui.pumpUntil(h.controller, state -> state.threads.loaded && state.threads.rows.size() == 1);
            equal(" opaque search ", h.controller.state().query, "search text is retained exactly");
            h.controller.setViewportAnchor(NativeInboxController.Screen.THREADS, 7, -13);

            CompletableFuture<NativeInbox.Page> history = h.historyReply();
            h.controller.openThread("opaque:thread/1");
            h.awaitRead(true);
            history.complete(page(Collections.singletonList(
                    message("old-id", "opaque:thread/1", "sender", "old body", 2L)), "history-tail"));
            h.ui.pumpUntil(h.controller, state -> state.history.loaded);
            h.controller.setViewportAnchor(NativeInboxController.Screen.HISTORY, 3, -4);
            h.controller.showThreads();
            NativeInboxController.State listState = h.controller.state();
            equal(NativeInboxController.Screen.THREADS, listState.screen, "back returns to thread list");
            equal(" opaque search ", listState.query, "search survives thread navigation");
            equal("opaque/cursor", listState.threads.nextCursor, "thread cursor survives history navigation");
            equal(7, listState.threads.firstVisible, "thread viewport position survives history navigation");
            equal(-13, listState.threads.topOffsetPx, "thread viewport offset survives history navigation");

            NativeInboxController.SavedState saved = h.controller.saveState();
            check(h.controller.restoreState(saved), "same explicit binding accepts its saved state");
            equal("opaque/cursor", h.controller.state().threads.nextCursor, "restore preserves the opaque cursor");
            equal(7, h.controller.state().threads.firstVisible, "restore preserves viewport anchor");

            h.controller.openThread("opaque:thread/1");
            equal(1, h.controller.state().history.rows.size(), "returning to the same thread keeps loaded history");
            check(h.reader.reads.isEmpty(), "cached thread return makes no duplicate native read");
            equal(3, h.controller.state().history.firstVisible, "history viewport survives back and return");
            equal(-4, h.controller.state().history.topOffsetPx, "history offset survives back and return");
        } finally {
            h.close();
        }
    }

    private static void changedQueryAndBindingRejectOldCompletions() throws Exception {
        Harness h = new Harness("/local/old.sqlite", "old-account");
        try {
            CompletableFuture<NativeInbox.Page> oldQuery = h.threadReply();
            h.controller.start();
            h.awaitRead(false);

            CompletableFuture<NativeInbox.Page> newQuery = h.threadReply();
            h.controller.setQuery("new query");
            Read queryRead = h.awaitRead(false);
            equal("/local/old.sqlite", queryRead.path, "query reload stays on explicit store");
            equal("old-account", queryRead.account, "query reload stays on explicit local account");
            equal(null, queryRead.cursor, "query change invalidates old continuation");
            oldQuery.complete(page(Collections.singletonList(
                    message("stale", "stale-thread", "s", "old", 1L)), "stale-cursor"));
            newQuery.complete(page(Collections.singletonList(
                    message("fresh", "fresh-thread", "s", "new query", 2L)), "query-cursor"));
            h.ui.pumpUntil(h.controller, state -> state.threads.loaded && state.threads.rows.size() == 1);
            equal("fresh", h.controller.state().threads.rows.get(0).id,
                    "completion from a previous query cannot replace current rows");
            equal("query-cursor", h.controller.state().threads.nextCursor,
                    "only current query cursor is retained");

            CompletableFuture<NativeInbox.Page> oldBinding = h.threadReply();
            h.controller.loadMoreThreads();
            Read oldRead = h.awaitRead(false);
            equal("query-cursor", oldRead.cursor, "old binding continuation uses exact cursor");
            CompletableFuture<NativeInbox.Page> newBinding = h.threadReply();
            h.controller.setBinding("/local/new.sqlite", "new-account");
            Read rebound = h.awaitRead(false);
            equal("/local/new.sqlite", rebound.path, "rebinding forwards new explicit path");
            equal("new-account", rebound.account, "rebinding forwards new local account");
            equal(null, rebound.cursor, "rebinding starts at first page");
            oldBinding.complete(page(Collections.singletonList(
                    message("crossed", "old-thread", "s", "wrong partition", 3L)), "bad-cursor"));
            newBinding.complete(page(Collections.singletonList(
                    message("new-owner", "new-thread", "s", "new partition", 4L)), null));
            h.ui.pumpUntil(h.controller, state -> state.threads.loaded && state.threads.rows.size() == 1);
            equal("new-owner", h.controller.state().threads.rows.get(0).id,
                    "old account/store completion is discarded");
            check(h.controller.state().threads.nextCursor == null,
                    "old account/store cursor is discarded");

            NativeInboxController.SavedState foreign = h.controller.saveState();
            h.controller.setBinding("/local/third.sqlite", "third-account");
            Read third = h.awaitRead(false);
            check(!h.controller.restoreState(foreign), "saved cursor state is rejected for another binding");
            equal("third-account", third.account, "new binding remains selected");
            equal("", h.controller.state().query, "new binding resets the search");
        } finally {
            h.close();
        }
    }

    private static void typedFailuresAndCloseAreExplicit() throws Exception {
        Harness h = new Harness("/local/failure.sqlite", "acct");
        try {
            CompletableFuture<NativeInbox.Page> failed = h.threadReply();
            h.controller.start();
            h.awaitRead(false);
            failed.complete(NativeInbox.Page.failure(NativeInbox.Error.BUSY));
            h.ui.pumpUntil(h.controller, state -> !state.loading
                    && state.threads.error == NativeInbox.Error.BUSY);
            equal(NativeInbox.Error.BUSY, h.controller.state().threads.error,
                    "typed storage error remains typed");

            CompletableFuture<NativeInbox.Page> pending = h.threadReply();
            h.controller.refreshThreads();
            h.awaitRead(false);
            int callbacksBeforeClose = h.delivered.size();
            h.controller.close();
            check(h.controller.state().closed, "close publishes closed terminal state to readers");
            // The reader can signal awaitRead before returning its future to the worker.
            h.worker.shutdown();
            check(h.worker.awaitTermination(5, TimeUnit.SECONDS), "retired read has finished");
            check(pending.isCancelled(), "close attempts to cancel pending NativeInbox future");
            pending.complete(page(Collections.singletonList(
                    message("late", "late-thread", "s", "late", 5L)), null));
            h.ui.drain();
            equal(callbacksBeforeClose, h.delivered.size(), "close suppresses later UI callbacks");
            check(h.controller.state().threads.rows.isEmpty(), "late page cannot mutate closed state");
        } finally {
            h.close();
        }
    }

    private static void changedQueryResumesPendingHistory() {
        FakeReader reader = new FakeReader();
        QueueExecutor worker = new QueueExecutor();
        QueueExecutor ui = new QueueExecutor();
        NativeInbox.Message stale = message("retired", "t", "s", "old", 1L);
        NativeInbox.Message head = message("head", "t", "s", "first", 3L);
        NativeInbox.Message tail = message("tail", "t", "s", "next", 2L);
        String cursor = "  next\n🧵";
        try (NativeInboxController controller = new NativeInboxController(
                "local", "account", reader, worker, ui, 32, null)) {
            reader.historyReplies.add(CompletableFuture.completedFuture(
                    page(Collections.singletonList(stale), "stale")));
            controller.openThread("t");
            worker.drain(); // Initial page finished, but the UI has not accepted it yet.
            reader.reads.remove();
            reader.historyReplies.add(CompletableFuture.completedFuture(
                    page(Collections.singletonList(head), cursor)));
            controller.setQuery("first search");
            ui.drain();
            check(controller.state().loading && controller.state().history.rows.isEmpty(),
                    "retired initial result cannot satisfy the new generation");
            worker.drain();
            equal(null, reader.reads.remove().cursor, "initial page resumes at the beginning");
            ui.drain();
            check(!controller.state().loading && controller.state().history.loaded,
                    "query change cannot strand the initial history read");
            equal("head", controller.state().history.rows.get(0).id, "only new initial result is applied");

            reader.historyReplies.add(CompletableFuture.completedFuture(
                    page(Collections.singletonList(stale), "retired cursor")));
            controller.loadMoreHistory();
            controller.loadMoreHistory();
            equal(1, worker.tasks.size(), "duplicate history continuation coalesces");
            worker.drain();
            equal(cursor, reader.reads.remove().cursor, "history continuation was in flight");
            reader.historyReplies.add(CompletableFuture.completedFuture(
                    page(Collections.singletonList(tail), null)));
            controller.setQuery("changed search");
            worker.drain();
            Read resumed = reader.reads.remove();
            equal(cursor, resumed.cursor, "query restart retains the exact history continuation");
            equal("t", resumed.threadId, "resumed read stays in the same thread");
            ui.drain();
            NativeInboxController.State state = controller.state();
            check(!state.loading && state.history.nextCursor == null, "continuation settles");
            equal(2, state.history.rows.size(), "only one page appended");
            equal("tail", state.history.rows.get(1).id, "late old page did not append");
            equal("changed search", state.query, "active query is preserved");
        }
    }

    private static void retiredCallbacksAndDuplicatePagesAreIgnored() {
        FakeReader reader = new FakeReader();
        QueueExecutor worker = new QueueExecutor();
        QueueExecutor ui = new QueueExecutor();
        List<NativeInboxController.State> callbacks = new ArrayList<>();
        try (NativeInboxController controller = new NativeInboxController(
                "local", "first", reader, worker, ui, 32, callbacks::add)) {
            reader.threadReplies.add(CompletableFuture.completedFuture(
                    page(Collections.emptyList(), "cursor")));
            controller.start();
            worker.drain();
            ui.drain();
            controller.setViewportAnchor(NativeInboxController.Screen.THREADS, 3, -4);
            long anchored = controller.state().revision;
            controller.setViewportAnchor(NativeInboxController.Screen.THREADS, 3, -4);
            equal(anchored, controller.state().revision, "unchanged viewport emits no new state");
            reader.threadReplies.add(CompletableFuture.completedFuture(
                    page(Collections.singletonList(message("old", "t", "s", "old", 1L)), "old cursor")));
            controller.loadMoreThreads();
            controller.loadMoreThreads();
            equal(1, worker.tasks.size(), "duplicate thread continuation coalesces");
            worker.drain();
            List<Runnable> delayed = new ArrayList<>();
            ui.tasks.drainTo(delayed);
            reader.threadReplies.add(CompletableFuture.completedFuture(
                    page(Collections.singletonList(message("fresh", "t", "s", "new", 2L)), null)));
            controller.setBinding("local", "second");
            worker.drain();
            ui.drain();
            int delivered = callbacks.size();
            for (Runnable task : delayed) task.run();
            ui.drain();
            equal(delivered, callbacks.size(), "out-of-order old notifications are ignored");
            equal("fresh", controller.state().threads.rows.get(0).id, "out-of-order page is ignored");
            equal(null, controller.state().threads.nextCursor, "stale account cursor stays retired");
            reader.threadReplies.add(CompletableFuture.completedFuture(
                    page(Collections.emptyList(), "late")));
            controller.refreshThreads();
            worker.drain();
            controller.close();
            ui.drain();
            equal(delivered, callbacks.size(), "queued completion cannot deliver after close");
            check(controller.state().closed && !controller.state().threads.loaded,
                    "queued completion cannot repopulate a retired controller");
        }
    }

    private static final class Search implements AutoCloseable {
        final FakeReader reader = new FakeReader();
        final QueueExecutor worker = new QueueExecutor();
        final QueueExecutor ui = new QueueExecutor();
        final List<NativeInboxController.State> shown = new ArrayList<>();
        final NativeInboxController controller = new NativeInboxController(
                "local", "owner", reader, worker, ui, 2, shown::add);

        Read queue(NativeInboxController.Screen target, NativeInbox.Page result) {
            check(worker.tasks.size() == 1, "one read pending on worker");
            CompletableFuture<NativeInbox.Page> future = CompletableFuture.completedFuture(result);
            switch (target) {
                case THREADS: reader.threadReplies.add(future); break;
                case SEARCH: reader.searchReplies.add(future); break;
                case HISTORY: reader.historyReplies.add(future); break;
            }
            worker.drain();
            Read read = reader.reads.remove();
            check(read.history == (target == NativeInboxController.Screen.HISTORY)
                    && (read.query != null) == (target == NativeInboxController.Screen.SEARCH),
                    "expected reader method");
            return read;
        }

        Read resolve(NativeInboxController.Screen target, NativeInbox.Page result) {
            Read read = queue(target, result);
            ui.drain();
            return read;
        }

        @Override public void close() { controller.close(); ui.drain(); }
    }

    private static final NativeInboxController.Screen THREADS = NativeInboxController.Screen.THREADS;
    private static final NativeInboxController.Screen SEARCH = NativeInboxController.Screen.SEARCH;
    private static final NativeInboxController.Screen HISTORY = NativeInboxController.Screen.HISTORY;
    private static final String SEARCH_TEXT = "  Cà phê \u0301☕\t";
    private static final NativeInbox.Message HIT = message(" newer🙂 ", " same ", "s", "one", 4L);
    private static final NativeInbox.Message OTHER = message(" older\n", " same ", "s", "two", 4L);
    private static final NativeInbox.Page HITS = new NativeInbox.Page(
            new NativeInbox.Message[]{HIT, OTHER}, " next🧵\n", 0);
    private static final NativeInbox.Page BUSY = NativeInbox.Page.failure(NativeInbox.Error.BUSY);
    private static final String BEFORE = " before\n🧵 ", AFTER = " after\u0000🪁 ";
    private static final NativeInbox.Page CENTER = new NativeInbox.Page(
            new NativeInbox.Message[]{OTHER}, BEFORE, AFTER, 0);
    private static final NativeInbox.Page ABOVE = new NativeInbox.Page(
            new NativeInbox.Message[]{HIT}, null, "above", 0);

    private static void openCenter(Search h) {
        NativeInboxController c = h.controller;
        c.loadNewerHistory();
        c.showSearch();
        c.setMessageQuery(SEARCH_TEXT);
        c.submitSearch();
        h.resolve(SEARCH, HITS);
        c.loadNewerHistory();
        c.openResult(OTHER);
        c.loadNewerHistory();
        equal(OTHER.id, h.resolve(HISTORY, CENTER).messageId, "first read opens the match");
        check(c.state().history.newerCount == 0 && AFTER.equals(c.state().history.newerCursor)
                && BEFORE.equals(c.state().history.nextCursor), "match has two independent cursors");
    }

    private static void quotedSourceNavigation() {
        NativeInboxCompose.Reply old = new NativeInboxCompose.Reply("not loaded", "s", "two");
        NativeInboxCompose.Reply recent = NativeInboxCompose.Reply.from(OTHER);
        NativeInboxCompose.Pending answer = new NativeInboxCompose.Pending("answer", "yes", 10, old);
        NativeInboxController.SavedState saved;
        NativeInboxController.HistoryPosition place = new NativeInboxController.HistoryPosition("answer", 0, -15);
        NativeInboxController.Pane base;
        NativeInboxEditor editor;
        try (Search h = new Search()) {
            NativeInboxController c = h.controller;
            openCenter(h);
            c.showLatest();
            h.resolve(HISTORY, HITS);
            base = c.state().history;
            h.reader.drafts = (command, done) -> done.accept(new NativeInboxCompose.Snapshot(7, "draft", recent,
                    new NativeInboxCompose.Pending[]{answer}, 0));
            editor = c.editorFor(c.state());
            editor.attach(() -> {});
            editor.select(3, 1);
            c.saveHistoryPosition(c.state(), place);
            NativeInboxController.State latest = c.state();
            c.openReply(latest, NativeInboxCompose.Reply.from(OTHER));
            c.openReply(latest, null);
            check(c.state() == latest, "detached or missing reference rejected");
            c.openReply(latest, recent);
            check(c.state().viewingReply && c.state().history.rows == base.rows
                    && c.state().history.newerCount == 1 && c.state().history.firstVisible == 1
                    && h.worker.tasks.isEmpty(), "recent quote reuses page without any read");
            c.showLatest();
            c.openReply(c.state(), old);
            check(c.editorFor(c.state()) == null && c.state().viewingReply
                    && OTHER.id.equals(c.state().selectedMessageId), "reference is a single read-only destination");
            c.back();
            c.openReply(latest, old);
            check(c.state().history == base && !c.state().viewingReply && c.historyPosition(c.state()) == place,
                    "Back restores origin and stale trigger cannot reopen it");
            c.openReply(c.state(), old);
            Read read = h.resolve(HISTORY, HITS);
            check(old.id.equals(read.messageId) && HIT.threadId.equals(read.threadId)
                    && c.state().history.error == NativeInbox.Error.READ_FAILED && c.state().history.rows.isEmpty(),
                    "unloaded quote checks the returned anchor");
            c.retry();
            h.resolve(HISTORY, new NativeInbox.Page(new NativeInbox.Message[]{
                    message(old.id, "elsewhere", "s", "two", 4L)}, null, 0));
            check(c.state().history.error == NativeInbox.Error.READ_FAILED && c.state().history.rows.isEmpty(),
                    "same opaque ID in another conversation refused");
            c.retry();
            saved = c.saveState();
        }
        try (Search h = new Search()) {
            NativeInboxController c = h.controller;
            check(c.restoreState(saved), "resume pending lookup after rotation");
            NativeInbox.Message exact = message(old.id, HIT.threadId, "s", "two", 1L);
            NativeInbox.Page result = new NativeInbox.Page(new NativeInbox.Message[]{exact}, BEFORE, AFTER, 0);
            check(old.id.equals(h.resolve(HISTORY, result).messageId) && c.state().history.rows.get(0) == exact,
                    "resume the same ID");
            c.loadNewerHistory();
            equal(AFTER, h.resolve(HISTORY, ABOVE).cursor, "newer context for original");
            c.loadMoreHistory();
            equal(BEFORE, h.queue(HISTORY, BUSY).cursor, "older cursor still usable");
            c.back();
            h.ui.drain();
            check(c.state().history == base && c.historyPosition(c.state()) == place && c.editorFor(c.state()) == editor
                    && editor.selectionStart() == 3 && editor.selectionEnd() == 1 && editor.reply() == recent,
                    "late read cannot alter the previous page, selection or reply");
            c.back();
            check(c.state().screen == SEARCH && c.state().results.rows.get(1) == OTHER,
                    "global results still below the conversation");
            c.showLatest();
            c.openThread(HIT.threadId);
            h.reader.drafts = (command, done) -> done.accept(new NativeInboxCompose.Snapshot(7, "draft", recent,
                    new NativeInboxCompose.Pending[]{answer}, 0));
            c.editorFor(c.state()).attach(() -> {});
            c.openReply(c.state(), recent);
            check(c.state().viewingReply, "reopen source");
            c.setBinding("elsewhere", "another owner");
            c.back();
            check(c.state().screen == THREADS && !c.state().viewingReply && c.state().history.rows.isEmpty(),
                    "rebind forgets the entire return path");
        }
    }

    private static void historyPagesInBothDirections() {
        try (Search h = new Search()) {
            NativeInboxController c = h.controller;
            openCenter(h);
            c.setViewportAnchor(HISTORY, 0, -14);
            NativeInboxController.Pane original = c.state().history;
            c.loadNewerHistory();
            c.loadNewerHistory();
            c.loadMoreHistory();
            Read failed = h.resolve(HISTORY, BUSY);
            check(h.reader.newerReads == 1 && AFTER.equals(failed.cursor) && failed.messageId == null
                    && OTHER.threadId.equals(failed.threadId) && "local".equals(failed.path)
                    && "owner".equals(failed.account) && failed.limit == 2,
                    "one newer request with the exact opaque cursor, thread and binding");
            check(c.state().history.rows == original.rows && c.state().history.error == NativeInbox.Error.BUSY,
                    "failed newer read retains the original rows");
            c.loadMoreHistory();
            c.loadNewerHistory();
            check(h.worker.tasks.isEmpty(), "a failure waits for explicit Retry");
            c.setViewportAnchor(HISTORY, 0, -7);
            check(c.restoreState(c.saveState()), "newer failure survives recreation");
            c.retry();
            c.retry();
            Read retry = h.resolve(HISTORY, ABOVE);
            check(h.reader.newerReads == 2 && AFTER.equals(retry.cursor), "retry repeats the newer read");
            NativeInboxController.Pane newer = c.state().history;
            check(newer.rows.size() == 2 && newer.rows.get(0) == HIT && newer.rows.get(1) == OTHER
                    && newer.newerCount == 1 && newer.firstVisible == 1 && newer.topOffsetPx == -7
                    && BEFORE.equals(newer.nextCursor) && "above".equals(newer.newerCursor),
                    "prepend shifts the viewport without replacing the older cursor");
            check(original.rows.size() == 1 && original.newerCount == 0 && original.topOffsetPx == -14,
                    "earlier immutable snapshots are unaffected");
            c.loadMoreHistory();
            c.loadNewerHistory();
            equal(BEFORE, h.resolve(HISTORY, BUSY).cursor, "older read after newer");
            c.retry();
            NativeInbox.Message oldest = message("oldest", OTHER.threadId, "sender", "early", 1);
            equal(BEFORE, h.resolve(HISTORY, page(Collections.singletonList(oldest), null)).cursor,
                    "older failure still retries the older read");
            check(h.reader.newerReads == 2 && "above".equals(c.state().history.newerCursor)
                    && c.state().history.rows.get(2) == oldest, "older append keeps newer boundary");
            c.loadNewerHistory();
            c.setViewportAnchor(HISTORY, 2, -37);
            NativeInbox.Message top = message("head", HIT.threadId, "s", "top", 10);
            NativeInbox.Message reply = message("reply", HIT.threadId, "s", "later", 9);
            equal("above", h.resolve(HISTORY, new NativeInbox.Page(
                    new NativeInbox.Message[]{top, reply}, null, null, 0)).cursor, "advance newer cursor");
            NativeInboxController.Pane all = c.state().history;
            check(all.nextCursor == null && all.newerCursor == null && all.rows.size() == 5
                    && all.rows.get(0) == top && all.rows.get(1) == reply && all.rows.get(2) == HIT
                    && all.rows.get(3) == OTHER && all.rows.get(4) == oldest && all.newerCount == 3
                    && all.firstVisible == 4 && all.topOffsetPx == -37, "nearest pages form a continuous list");
            c.loadNewerHistory();
            c.loadMoreHistory();
            c.back();
            c.openResult(OTHER);
            check(h.worker.tasks.isEmpty() && c.state().history.rows == all.rows
                    && c.state().history.firstVisible == 3 && c.state().history.topOffsetPx == 0,
                    "cached result opens at the original match after multiple prepends");
        }
    }

    private static void retiredNewerReadsCannotReturn() {
        try (Search h = new Search()) {
            NativeInboxController c = h.controller;
            openCenter(h);
            c.loadNewerHistory();
            h.queue(HISTORY, ABOVE);
            c.setQuery("thread filter");
            h.ui.drain();
            check(c.state().loading && c.state().history.newerCount == 0, "filter retires queued page");
            equal(AFTER, h.resolve(HISTORY, ABOVE).cursor, "filter restart retains direction and cursor");
            check(h.reader.newerReads == 2 && c.state().history.newerCount == 1, "only one prepend");
            c.loadNewerHistory();
            h.queue(HISTORY, BUSY);
            c.restoreState(c.saveState());
            h.ui.drain();
            check(!c.state().loading && c.state().history.error == NativeInbox.Error.NONE
                    && "above".equals(c.state().history.newerCursor), "interrupted newer read stays available");
            c.loadNewerHistory();
            h.queue(HISTORY, ABOVE);
            c.back();
            c.openResult(OTHER);
            h.ui.drain();
            check(c.state().history.rows.size() == 2, "returning to the same hit retires queued newer rows");
            c.loadNewerHistory();
            h.queue(HISTORY, BUSY);
            c.back();
            c.openResult(HIT);
            h.ui.drain();
            check(c.state().history.rows.isEmpty() && c.state().history.error == NativeInbox.Error.NONE,
                    "newer failure cannot cross anchors in the same conversation");
            h.resolve(HISTORY, HITS);
            c.back();
            c.openResult(OTHER);
            h.resolve(HISTORY, CENTER);
            c.loadNewerHistory();
            h.queue(HISTORY, ABOVE);
            c.showLatest();
            h.ui.drain();
            check(c.state().history.newerCursor == null && c.state().history.rows.isEmpty(),
                    "Latest retires a queued newer read");
            h.resolve(HISTORY, HITS);
            c.back();
            c.openResult(OTHER);
            h.resolve(HISTORY, CENTER);
            c.loadNewerHistory();
            h.queue(HISTORY, ABOVE);
            NativeInboxController.SavedState saved = c.saveState();
            c.setBinding("local", "second");
            h.ui.drain();
            check(!c.restoreState(saved) && c.state().history.rows.isEmpty()
                    && c.state().history.newerCursor == null, "owner switch clears newer state");
            h.resolve(THREADS, HITS);
            openCenter(h);
            c.loadNewerHistory();
            h.queue(HISTORY, ABOVE);
            h.shown.clear();
            c.close();
            h.ui.drain();
            check(c.state().history.newerCount == 0 && h.shown.isEmpty(), "close retires queued newer read");
        }
    }

    private static void searchRetainsPagesAndExactAnchors() {
        try (Search h = new Search()) {
            NativeInboxController c = h.controller;
            c.setQuery("  same ");
            h.resolve(THREADS, HITS);
            c.setViewportAnchor(THREADS, 1, -8);
            NativeInboxController.Pane threads = c.state().threads;
            c.showSearch();
            c.setMessageQuery("\t\u0085\u2003\u00a0 ");
            c.submitSearch();
            c.setMessageQuery(SEARCH_TEXT);
            check(h.worker.tasks.isEmpty(), "blank submission and editing both avoid reads");
            c.submitSearch();
            c.submitSearch();
            c.loadMore(SEARCH);
            Read first = h.resolve(SEARCH, HITS);
            check("local".equals(first.path) && "owner".equals(first.account)
                    && first.limit == 2 && first.cursor == null, "search uses this partition and page size");
            equal(SEARCH_TEXT, first.query, "search forwards the raw query");
            check(c.state().results.rows.size() == 2 && c.state().threads == threads,
                    "search result set independent of thread filter and pages");
            c.setViewportAnchor(SEARCH, 1, -23);
            c.loadMore(SEARCH);
            c.loadMore(SEARCH);
            Read more = h.resolve(SEARCH, BUSY);
            equal(SEARCH_TEXT, more.query, "continuation preserves raw query");
            equal(HITS.nextCursor, more.cursor, "continuation preserves opaque cursor");
            check(c.state().results.error == NativeInbox.Error.BUSY && c.state().results.rows.size() == 2,
                    "failure keeps committed hits");
            c.retry();
            c.retry();
            Read retry = h.resolve(SEARCH, page(Collections.emptyList(), null));
            equal(more.cursor, retry.cursor, "retry uses the failed continuation");
            equal(more.query, retry.query, "retry uses the same query");
            NativeInboxController.Pane results = c.state().results;
            check(results.firstVisible == 1 && results.topOffsetPx == -23 && results.nextCursor == null,
                    "results anchor survives the final page");
            c.loadMore(SEARCH);
            c.openResult(message(OTHER.id, OTHER.threadId, "s", "old row", 4L));
            check(c.state().screen == SEARCH && h.worker.tasks.isEmpty(), "only a current row opens");
            c.openResult(OTHER);
            Read anchored = h.resolve(HISTORY, BUSY);
            equal(OTHER.threadId, anchored.threadId, "exact thread");
            equal(OTHER.id, anchored.messageId, "exact initial message ID");
            c.retry();
            Read retried = h.resolve(HISTORY, page(Collections.singletonList(OTHER), "history-tail"));
            equal(OTHER.id, retried.messageId, "initial failure retries the selected message");
            c.loadMore(HISTORY);
            Read tail = h.resolve(HISTORY, page(Collections.emptyList(), null));
            equal(null, tail.messageId, "history pagination uses ordinary history");
            equal("history-tail", tail.cursor, "anchored history continuation is opaque");
            c.setViewportAnchor(HISTORY, 0, -29);
            c.back();
            check(c.state().screen == SEARCH && c.state().results == results, "Back restores results");
            c.openResult(OTHER);
            check(h.worker.tasks.isEmpty() && c.state().history.topOffsetPx == 0,
                    "reopening a cached result returns to the match");
            c.back();
            c.openResult(HIT);
            check(c.state().history.rows.isEmpty(), "another match in the same thread invalidates history");
            equal(HIT.id, h.resolve(HISTORY, HITS).messageId, "other hit starts at its own anchor");
            c.showLatest();
            Read latest = h.resolve(HISTORY, page(Collections.singletonList(HIT), null));
            check(latest.messageId == null && latest.cursor == null && HIT.threadId.equals(latest.threadId),
                    "Latest starts at the head of the same conversation");
            c.back();
            check(c.state().screen == SEARCH && c.state().results == results,
                    "Latest preserves the search return path");
            c.back();
            check(c.state().screen == THREADS && c.state().threads == threads && "  same ".equals(c.state().query),
                    "second Back preserves the thread filter, cursor, rows and position");
            c.showSearch();
            check(c.state().results == results && h.worker.tasks.isEmpty(), "return without a duplicate scan");
        }
    }

    private static void retiredSearchAndHistoryCannotReturn() {
        try (Search h = new Search()) {
            NativeInboxController c = h.controller;
            c.start();
            h.resolve(THREADS, page(Collections.emptyList(), null));
            c.showSearch();
            c.setMessageQuery(SEARCH_TEXT);
            c.submitSearch();
            h.queue(SEARCH, BUSY);
            c.setMessageQuery("changed");
            c.setMessageQuery(SEARCH_TEXT);
            c.submitSearch();
            h.ui.drain();
            check(c.state().loading && c.state().results.error == NativeInbox.Error.NONE,
                    "queued failure cannot cross a query round trip");
            h.queue(SEARCH, HITS);
            c.back();
            c.showSearch();
            h.ui.drain();
            check(c.state().loading && c.state().results.rows.isEmpty(), "route round trip retires old results");
            h.resolve(SEARCH, HITS);
            c.openResult(HIT);
            h.queue(HISTORY, HITS);
            c.back();
            c.openResult(OTHER);
            h.ui.drain();
            check(c.state().loading && c.state().history.rows.isEmpty(), "queued wrong anchor is retired");
            h.queue(HISTORY, BUSY);
            c.showLatest();
            h.ui.drain();
            check(c.state().loading && c.state().selectedMessageId == null
                    && c.state().history.error == NativeInbox.Error.NONE, "Latest retires a queued anchor error");
            h.resolve(HISTORY, HITS);
            c.back();
            c.loadMore(SEARCH);
            h.queue(SEARCH, HITS);
            NativeInboxController.SavedState saved = c.saveState();
            h.shown.clear();
            c.setBinding("local", "other");
            check(!c.restoreState(saved), "another owner rejects saved results");
            h.resolve(THREADS, BUSY);
            check(!h.shown.isEmpty(), "replacement binding publishes state");
            for (NativeInboxController.State state : h.shown) {
                check(state.messageQuery.isEmpty() && state.results.rows.isEmpty() && !state.submitted
                        && state.history.rows.isEmpty() && state.results.nextCursor == null,
                        "old text, cursor and hits stay private after rebind");
            }
            c.setBinding("different", "owner");
            check(!c.restoreState(saved), "another file rejects saved results");
            h.resolve(THREADS, BUSY);
            c.showSearch();
            c.setMessageQuery(SEARCH_TEXT);
            c.submitSearch();
            h.queue(SEARCH, HITS);
            h.shown.clear();
            c.close();
            h.ui.drain();
            check(c.state().results.rows.isEmpty() && h.shown.isEmpty(), "close suppresses queued results");
        }
    }

    private static void recreationPreservesPendingWork() {
        try (Search h = new Search()) {
            NativeInboxController c = h.controller;
            c.showSearch();
            c.setMessageQuery(SEARCH_TEXT);
            check(c.restoreState(c.saveState()) && h.worker.tasks.isEmpty(), "draft survives without submitting");
            c.submitSearch();
            h.queue(SEARCH, BUSY);
            check(c.restoreState(c.saveState()), "in-flight search survives recreation");
            equal(SEARCH_TEXT, h.resolve(SEARCH, HITS).query, "initial search resumes exactly");
            c.loadMore(SEARCH);
            h.queue(SEARCH, BUSY);
            c.restoreState(c.saveState());
            h.ui.drain();
            check(!c.state().loading && h.worker.tasks.isEmpty() && c.state().results.rows.size() == 2
                    && HITS.nextCursor.equals(c.state().results.nextCursor)
                    && c.state().results.error == NativeInbox.Error.NONE,
                    "continuation remains available without restoring the queued error");
            c.openResult(OTHER);
            h.queue(HISTORY, HITS);
            c.restoreState(c.saveState());
            h.ui.drain();
            check(c.state().loading && c.state().history.rows.isEmpty(), "restoring retires pending anchor result");
            equal(OTHER.id, h.resolve(HISTORY, BUSY).messageId, "resume at the exact selected message");
            c.restoreState(c.saveState());
            check(!c.state().loading && c.state().history.error == NativeInbox.Error.BUSY,
                    "restoring a failed initial read leaves Retry available");
            c.retry();
            equal(OTHER.id, h.resolve(HISTORY, page(Collections.singletonList(OTHER), null)).messageId,
                    "explicit retry preserves anchor after restore");
            c.back();
            check(c.state().screen == SEARCH && c.state().results.rows.size() == 2,
                    "restored history returns to its own results");
        }
    }

    private static void liveHistoryRecoversOnCommit() {
        try (Search h = new Search()) {
            h.reader.live = true;
            NativeInboxController c = h.controller;
            c.openThread(HIT.threadId);
            h.resolve(HISTORY, BUSY);
            NativeInbox.Changes.publish("local", "owner");
            h.ui.drain();
            h.resolve(HISTORY, page(Collections.singletonList(OTHER), null));
            NativeInbox.Changes.publish("local", "owner");
            h.ui.drain();
            c.refreshUpdates(c.state(), null);
            h.resolve(HISTORY, NativeInbox.Page.failure(NativeInbox.Error.READ_FAILED));
            check(c.state().updatesAvailable && h.worker.tasks.isEmpty(), "no retry loop after a failed refresh");
            NativeInbox.Changes.publish("local", "owner");
            h.ui.drain();
            check(c.state().history.error == NativeInbox.Error.NONE && c.state().updatesAvailable
                    && c.state().history.rows.get(0) == OTHER, "next commit reopens catch-up with old rows visible");
            c.refreshUpdates(c.state(), null);
            h.resolve(HISTORY, HITS);
            check(!c.state().updatesAvailable && c.state().history.rows.get(0) == HIT, "new group message visible");
        }
    }

    private static void insertsRespectSnapshotAndBinding() {
        try (Search h = new Search()) {
            NativeInboxController c = h.controller;
            c.start();
            h.queue(THREADS, HITS);
            for (int i = 0; i < 500; i++) NativeInbox.Changes.publish("local", "owner");
            check(h.ui.tasks.size() == 3, "burst posts one insert beside loading and completion");
            h.ui.drain();
            check(c.state().updatesAvailable && c.state().threads.rows.size() == 2,
                    "commit racing an initial read cannot be lost");
            NativeInboxController.State first = c.state();
            c.loadMoreThreads();
            c.refreshUpdates(first, null);
            Read continuation = h.resolve(THREADS, page(Collections.singletonList(OTHER), null));
            equal(HITS.nextCursor, continuation.cursor, "continuation uses the previous snapshot");
            check(c.state().updatesAvailable && c.state().threads.paged,
                    "older page does not consume an insert");
            NativeInboxController.State shown = c.state();
            c.refreshUpdates(shown, null);
            check(c.state().loading && c.state().threads.rows == shown.threads.rows,
                    "refresh retains visible rows");
            equal(null, h.resolve(THREADS, BUSY).cursor, "refresh uses an initial read");
            check(c.state().updatesAvailable && c.state().threads.rows == shown.threads.rows
                            && c.state().threads.retryRefresh,
                    "failed refresh keeps rows and retry direction");
            c.retry();
            NativeInbox.Changes.publish("local", "owner");
            equal(null, h.resolve(THREADS, HITS).cursor, "retry starts a new snapshot");
            check(c.state().updatesAvailable && !c.state().threads.paged
                            && c.state().threads.rows == HITS.messages,
                    "a second insert during refresh stays visible");
            c.refreshUpdates(c.state(), null);
            h.resolve(THREADS, HITS);
            check(!c.state().updatesAvailable, "successful fresh read consumes updates");
            NativeInbox.Changes.publish("other-file", "owner");
            NativeInbox.Changes.publish("local", "other-owner");
            check(h.ui.tasks.isEmpty(), "other bindings never dispatch");
            NativeInbox.Changes.publish("local", "owner");
            c.setBinding("local", "different");
            check(!c.state().updatesAvailable && c.state().threads.rows.isEmpty(),
                    "rebind retires the old snapshot");
            h.resolve(THREADS, HITS);
            NativeInbox.Changes.publish("local", "owner");
            check(!c.state().updatesAvailable && h.ui.tasks.isEmpty(), "old binding detached");
            NativeInbox.Changes.publish("local", "different");
            h.ui.drain();
            check(c.state().updatesAvailable, "new binding observes its own commits");
            c.refreshUpdates(c.state(), null);
            h.queue(THREADS, HITS);
            c.close();
            h.ui.drain();
            NativeInbox.Changes.publish("local", "different");
            check(c.state().closed && !c.state().updatesAvailable && h.ui.tasks.isEmpty(),
                    "close retires subscriptions and late results");
        }
    }

    private static void insertsDuringNavigationAndRecreation() {
        NativeInboxController.SavedState saved;
        try (Search h = new Search()) {
            NativeInboxController c = h.controller;
            c.start();
            h.resolve(THREADS, HITS);
            c.showSearch();
            c.setMessageQuery(SEARCH_TEXT);
            NativeInbox.Changes.publish("local", "owner");
            h.ui.drain();
            check(!c.state().updatesAvailable && !c.state().submitted && h.worker.tasks.isEmpty(),
                    "incoming messages never submit a draft search");
            c.submitSearch();
            h.resolve(SEARCH, HITS);
            check(!c.state().updatesAvailable, "new search includes current generation");
            c.openResult(OTHER);
            h.resolve(HISTORY, CENTER);
            c.loadNewerHistory();
            NativeInbox.Changes.publish("local", "owner");
            h.resolve(HISTORY, new NativeInbox.Page(new NativeInbox.Message[]{HIT}, null, null, 0));
            check(c.state().updatesAvailable && c.state().history.newerCount == 1,
                    "prepending from a snapshot cannot erase new inserts");
            c.refreshUpdates(c.state(), null);
            Read anchor = h.resolve(HISTORY, CENTER);
            equal(OTHER.id, anchor.messageId, "refresh keeps the selected match");
            check(!c.state().updatesAvailable && c.state().history.newerCount == 0,
                    "fresh match resets both sides");
            c.back();
            check(c.state().updatesAvailable, "inactive results remain marked");
            c.refreshUpdates(c.state(), null);
            Read search = h.resolve(SEARCH, HITS);
            equal(SEARCH_TEXT, search.query, "refresh preserves raw query");
            check(search.cursor == null && !c.state().updatesAvailable, "new search starts at latest");
            saved = c.saveState();
        }
        NativeInbox.Changes.publish("local", "owner");
        try (Search h = new Search()) {
            NativeInboxController c = h.controller;
            check(c.restoreState(saved) && c.state().updatesAvailable && c.state().screen == SEARCH,
                    "commit between destruction and restoration survives");
            c.back();
            check(c.state().updatesAvailable && c.state().screen == THREADS,
                    "older thread list independently retains its own generation");
        }
    }

    private static void closeDoesNotJoinItsWorker() throws Exception {
        // Exercise the production ownership path without a wall-clock threshold or a real Looper.
        ExecutorService worker = new ThreadPoolExecutor(
                1, 1, 0L, TimeUnit.SECONDS, new LinkedBlockingQueue<Runnable>()) {
            @Override public boolean awaitTermination(long timeout, TimeUnit unit) {
                throw new AssertionError("close must never wait for worker termination");
            }
        };
        try {
            java.lang.reflect.Constructor<NativeInboxController> constructor =
                    NativeInboxController.class.getDeclaredConstructor(String.class, String.class,
                            NativeInboxController.Reader.class, Executor.class, Executor.class,
                            int.class, NativeInboxController.Listener.class, boolean.class);
            constructor.setAccessible(true);
            NativeInboxController controller = constructor.newInstance("local", "account",
                    new FakeReader(), worker, new QueueExecutor(), 32, null, true);
            controller.close();
            check(worker.isShutdown(), "close requests shutdown of its owned worker");
        } finally {
            worker.shutdownNow();
        }
    }

    private static NativeInbox.Message message(String id, String thread, String sender,
            String body, long timestamp) {
        return new NativeInbox.Message(id, thread, sender, body, timestamp);
    }

    private static NativeInbox.Page page(List<NativeInbox.Message> messages, String cursor) {
        return new NativeInbox.Page(messages.toArray(new NativeInbox.Message[messages.size()]), cursor, 0);
    }

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    private static void equal(Object expected, Object actual, String message) {
        assertions++;
        if (expected == null ? actual != null : !expected.equals(actual)) {
            throw new AssertionError(message + ": expected=" + expected + " actual=" + actual);
        }
    }
}
