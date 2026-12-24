package org.messengpui.nativeapp;

import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.TimeUnit;

/** Runs the controller against the packet-backed SQLite fixture through real JNI. */
public final class NativeInboxIntegrationTest implements NativeInboxController.Reader {
    private static final String THREAD = "messengpui-inbox-v1:account:7:other:7:8";
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final BlockingQueue<Runnable> ui = new LinkedBlockingQueue<>();
    private String historyCursor, newerCursor;
    private String messageId, searchCursor, searchQuery;
    private int assertions;

    @Override public Future<NativeInbox.Page> readThreads(
            String path, String account, String cursor, int limit) {
        return NativeInbox.readThreads(path, account, cursor, limit);
    }

    @Override public Future<NativeInbox.Page> readHistory(
            String path, String account, String thread, String cursor, int limit) {
        historyCursor = cursor;
        messageId = null;
        return NativeInbox.readHistory(path, account, thread, cursor, limit);
    }

    @Override public Future<NativeInbox.Page> readNewerHistory(
            String path, String account, String thread, String cursor, int limit) {
        newerCursor = cursor;
        return NativeInbox.readNewerHistory(path, account, thread, cursor, limit);
    }

    @Override public Future<NativeInbox.Page> searchMessages(
            String path, String account, String query, String cursor, int limit) {
        searchQuery = query;
        searchCursor = cursor;
        return NativeInbox.searchMessages(path, account, query, cursor, limit);
    }

    @Override public Future<NativeInbox.Page> readFromMessage(
            String path, String account, String thread, String id, int limit) {
        messageId = id;
        return NativeInbox.readFromMessage(path, account, thread, id, limit);
    }

    @Override public Future<NativeInbox.Page> searchThread(String path, String account, String thread,
            String query, String cursor, int limit) {
        searchCursor = cursor;
        searchQuery = query;
        return NativeInbox.searchThread(path, account, thread, query, cursor, limit);
    }

    // The controller waits for each JNI future on this serial worker. A barrier lets us
    // hold a completed read in the UI queue across close or rebind without sleeps.
    private void awaitWorker() throws Exception {
        worker.submit(() -> {}).get(10, TimeUnit.SECONDS);
    }

    private void settle() throws Exception {
        awaitWorker();
        Runnable callback;
        while ((callback = ui.poll()) != null) callback.run();
    }

    private void settleEditor(NativeInboxEditor editor) throws Exception {
        drainEditor(editor);
        check(editor.error() == NativeInboxCompose.Error.NONE, "editor work succeeded");
    }

    private void drainEditor(NativeInboxEditor editor) throws Exception {
        while (editor.busy()) {
            Runnable task = ui.poll(10, TimeUnit.SECONDS);
            if (task == null) throw new AssertionError("missing editor completion");
            task.run();
        }
    }

    private void competingEditors(String path) throws Exception {
        Path copy = Files.copy(Paths.get(path), Paths.get(path + ".concurrent"));
        NativeInboxCompose.Store store = NativeInboxCompose.bind(copy.toString(), "7", THREAD, ui::add);
        NativeInboxEditor first = new NativeInboxEditor(store);
        NativeInboxEditor second = new NativeInboxEditor(store);
        first.attach(() -> {});
        settleEditor(first);
        first.edit("same");
        first.flush();
        settleEditor(first);
        second.attach(() -> {});
        settleEditor(second);
        first.queue();
        settleEditor(first);
        second.edit("");
        second.flush();
        // The earlier queue also cleared this draft. Hold the rejected save's callback
        // while the user retypes the same message and taps Queue.
        second.edit("same");
        second.queue();
        drainEditor(second);
        check(second.error() == NativeInboxCompose.Error.CONFLICT && second.text().equals("same")
                && !second.queueing(), "stale save requires a decision");
        NativeInboxEditor disk = new NativeInboxEditor(store);
        disk.attach(() -> {});
        settleEditor(disk);
        check(disk.pending().size() == 1 && disk.pending().get(0).body.equals("same")
                && disk.text().isEmpty(), "only the first editor queued a message");
    }

    private void compose(String path) throws Exception {
        // The runner removes this separate copy, including its companion file.
        Path copy = Files.copy(Paths.get(path), Paths.get(path + ".local"));
        NativeInboxController.SavedState saved;
        NativeInboxEditor editor;
        Runnable observer = () -> {};
        try (NativeInboxController first = new NativeInboxController(copy.toString(), "7",
                new NativeInboxController.NativeReader(), worker, ui::add, 1, null)) {
            first.start();
            settle();
            check(first.editorFor(first.state()) == null, "no thread-list editor");
            first.openThread(THREAD);
            NativeInboxController.State loading = first.state();
            check(first.editorFor(loading) == null, "wait for verified history");
            settle();
            check(first.editorFor(loading) == null, "retired state cannot attach");
            editor = first.editorFor(first.state());
            editor.attach(observer);
            settleEditor(editor);
            check(editor.loaded() && editor.pending().isEmpty(), "existing conversation opens empty");
            editor.edit("first message 🧵");
            editor.queue();
            editor.edit("second draft");
            editor.select(3, 8);
            first.loadMoreHistory();
            check(first.editorFor(first.state()) == editor, "paging keeps the active editor");
            saved = first.saveState();
            editor.detach(observer);
        }
        try (NativeInboxController next = new NativeInboxController(copy.toString(), "7",
                new NativeInboxController.NativeReader(), worker, ui::add, 1, null)) {
            check(next.restoreState(saved) && editor == next.editorFor(next.state()), "rotation reuses editor");
            editor.attach(observer);
            settleEditor(editor);
            check(editor.pending().size() == 1 && editor.pending().get(0).body.equals("first message 🧵")
                    && editor.text().equals("second draft") && editor.selectionStart() == 3
                    && editor.selectionEnd() == 8, "latest text and selection survive queue completion");
            editor.detach(observer);
            NativeInbox.Message original = next.state().threads.rows.get(0);
            next.back();
            NativeInbox.Message changed = next.state().threads.rows.get(0);
            check(original.preview == null && changed.preview != null && changed.preview.draft
                    && changed.preview.pendingCount == 1 && changed.preview.excerpt.equals("second draft")
                    && changed.id.equals(original.id) && changed.body.equals(original.body),
                    "Back updates only the committed local preview on the cached thread");
            next.openThread(THREAD);
            NativeInboxEditor reopened = next.editorFor(next.state());
            check(reopened != null && reopened != editor, "reopen reads current storage");
            reopened.attach(observer);
            settleEditor(reopened);
            check(reopened.pending().size() == 1 && reopened.text().equals("second draft"),
                    "pending text and draft committed separately");
            reopened.edit("");
            reopened.flush();
            settleEditor(reopened);
            reopened.detach(observer);
            next.back();
            NativeInbox.Preview cleared = next.state().threads.rows.get(0).preview;
            check(!cleared.draft && cleared.pendingCount == 1 && cleared.excerpt.equals("first message 🧵"),
                    "clearing the draft reveals the pending message");
            next.showSearch();
            next.setMessageQuery("BODY");
            next.submitSearch();
            settle();
            next.openResult(next.state().results.rows.get(0));
            settle();
            check(next.editorFor(next.state()) == null, "exact result has no local prefix");
            next.showLatest();
            settle();
            check(next.editorFor(next.state()) != null, "latest allows composition");
            NativeInboxEditor latest = next.editorFor(next.state());
            latest.attach(observer);
            settleEditor(latest);
            latest.remove(latest.pending().get(0));
            settleEditor(latest);
            latest.detach(observer);
            next.back();
            check(next.state().screen == NativeInboxController.Screen.SEARCH
                    && next.state().results.rows.get(0).preview == null, "search stays received only");
            next.back();
            NativeInbox.Preview empty = next.state().threads.rows.get(0).preview;
            check(!empty.draft && empty.pendingCount == 0 && empty.excerpt.isEmpty(),
                    "removal from Latest reaches the cached inbox through search");
            next.setBinding(copy.toString(), "other");
            check(!next.restoreState(saved) && next.editorFor(next.state()) == null,
                    "rebound owner cannot retrieve old draft");
        }
        check(java.util.Arrays.equals(Files.readAllBytes(copy), Files.readAllBytes(Paths.get(path))),
                "no change to received data");
    }

    private void nestedSearch(String path) throws Exception {
        NativeInboxController.SavedState saved;
        NativeInboxController.Pane initial, global;
        try (NativeInboxController first = new NativeInboxController(path, "7", this, worker, ui::add, 1, null)) {
            first.start();
            settle();
            first.showSearch();
            first.setMessageQuery("hello");
            first.submitSearch();
            settle();
            global = first.state().results;
            first.openResult(global.rows.get(0));
            settle();
            first.findInConversation(first.state());
            check(first.state().searchThreadId == null, "no nested search at an exact result");
            first.showLatest();
            settle();
            initial = first.state().history;
            first.findInConversation(first.state());
            first.setMessageQuery(" \"o\" ");
            first.submitSearch();
            settle();
            String cursor = first.state().results.nextCursor;
            check(cursor != null && searchQuery.equals(" \"o\" ") && first.state().searchThreadId.equals(THREAD),
                    "scoped lookup reaches SQLite through JNI");
            first.loadMore(NativeInboxController.Screen.SEARCH);
            settle();
            check(cursor.equals(searchCursor) && first.state().results.rows.size() == 2,
                    "both thread results loaded without touching history");
            first.setViewportAnchor(NativeInboxController.Screen.SEARCH, 1, -19);
            first.openResult(first.state().results.rows.get(1));
            settle();
            check("mid.peer".equals(messageId), "exact scoped hit opens by opaque ID");
            saved = first.saveState();
        }
        try (NativeInboxController next = new NativeInboxController(path, "7", this, worker, ui::add, 1, null)) {
            check(next.restoreState(saved), "recreate in nested hit");
            next.back();
            check(next.state().searchThreadId.equals(THREAD) && next.state().results.firstVisible == 1
                    && next.state().results.topOffsetPx == -19 && next.state().results.rows.size() == 2,
                    "Back from hit restores scoped query and viewport");
            next.back();
            check(next.state().history == initial && next.state().returnToSearch
                    && next.state().selectedMessageId == null && next.state().searchThreadId == null,
                    "return to exact pre-search history");
            next.back();
            check(next.state().screen == NativeInboxController.Screen.SEARCH && next.state().results == global
                    && "hello".equals(next.state().messageQuery), "original inbox search remains intact");
            next.back();
            check(next.state().screen == NativeInboxController.Screen.THREADS, "Back closes the outer search");
            settle();
        }
    }

    private void run(String path) throws Exception {
        NativeInboxController.SavedState saved;
        String cursor;
        List<NativeInboxController.State> retired = new ArrayList<>();
        try (NativeInboxController first = new NativeInboxController(
                path, "7", this, worker, ui::add, 1, retired::add)) {
            first.start();
            settle();
            check(first.state().threads.rows.size() == 1 && THREAD.equals(first.state().threads.rows.get(0).threadId),
                    "fixture exposes its exact thread head");
            first.openThread(first.state().threads.rows.get(0).threadId);
            settle();
            cursor = first.state().history.nextCursor;
            check(first.state().history.rows.size() == 1 && cursor != null, "first page has a continuation");
            check("mid.0001:opaque".equals(first.state().history.rows.get(0).id), "newest message first");
            check(!retired.isEmpty(), "original listener received state");
            retired.clear();
            first.loadMoreHistory();
            awaitWorker();
            saved = first.saveState();
        }

        List<NativeInboxController.State> active = new ArrayList<>();
        try (NativeInboxController next = new NativeInboxController(
                path, "7", this, worker, ui::add, 1, active::add)) {
            check(next.restoreState(saved), "matching binding accepts prior controller state");
            settle();
            check(retired.isEmpty(), "old controller suppresses queued callbacks after close");
            check(next.state().screen == NativeInboxController.Screen.HISTORY
                    && THREAD.equals(next.state().selectedThreadId), "same conversation restored");
            check(next.state().history.rows.size() == 1 && cursor.equals(next.state().history.nextCursor),
                    "restoration preserves only committed rows and the exact continuation");
            historyCursor = null;
            next.loadMoreHistory();
            settle();
            check(cursor.equals(historyCursor), "same opaque cursor reaches JNI on the new controller");
            check(next.state().history.rows.size() == 2 && next.state().history.nextCursor == null,
                    "last page appends once and exhausts history");
            check("mid.0001:opaque".equals(next.state().history.rows.get(0).id)
                    && "mid.peer".equals(next.state().history.rows.get(1).id), "exact message order");

            next.back();
            next.showSearch();
            String query = "  \"O\" \t";
            next.setMessageQuery(query);
            next.submitSearch();
            settle();
            String continuation = next.state().results.nextCursor;
            check(next.state().results.rows.size() == 1 && continuation != null
                    && query.equals(searchQuery) && searchCursor == null, "raw search through JNI");
            next.loadMore(NativeInboxController.Screen.SEARCH);
            settle();
            check(query.equals(searchQuery) && continuation.equals(searchCursor)
                    && next.state().results.rows.size() == 2 && next.state().results.nextCursor == null,
                    "both matching rows returned in the same thread");
            NativeInboxController.Pane matches = next.state().results;
            next.openResult(matches.rows.get(1));
            settle();
            check("mid.peer".equals(messageId) && next.state().history.rows.size() == 1
                    && messageId.equals(next.state().history.rows.get(0).id)
                    && next.state().history.nextCursor == null && next.state().history.newerCursor != null,
                    "older hit skips a cached newer head");
            String forward = next.state().history.newerCursor;
            next.loadNewerHistory();
            awaitWorker();
            check(next.restoreState(next.saveState()), "restore before newer completion");
            settle();
            check(next.state().history.rows.size() == 1 && forward.equals(next.state().history.newerCursor),
                    "queued newer completion discarded on restore");
            newerCursor = null;
            next.loadNewerHistory();
            settle();
            check(forward.equals(newerCursor) && next.state().history.newerCursor == null
                    && next.state().history.nextCursor == null && next.state().history.rows.size() == 2,
                    "opaque newer continuation reaches JNI and exhausts this page");
            check("mid.0001:opaque".equals(next.state().history.rows.get(0).id)
                    && "mid.peer".equals(next.state().history.rows.get(1).id)
                    && next.state().history.firstVisible == 1 && next.state().history.newerCount == 1,
                    "prepend keeps the same match visible");
            next.back();
            next.openResult(matches.rows.get(1));
            check(next.state().history.firstVisible == 1 && !next.state().loading,
                    "reopen same result with newer context intact");
            next.back();
            next.openResult(matches.rows.get(0));
            settle();
            String anchorCursor = next.state().history.nextCursor;
            check("mid.0001:opaque".equals(messageId) && anchorCursor != null,
                    "same thread opens at the newly selected message");
            next.loadMoreHistory();
            settle();
            check(messageId == null && anchorCursor.equals(historyCursor)
                    && "mid.peer".equals(next.state().history.rows.get(1).id),
                    "ordinary history continues an exact result");
            next.showLatest();
            settle();
            check(messageId == null && historyCursor == null && next.state().selectedMessageId == null
                    && "mid.0001:opaque".equals(next.state().history.rows.get(0).id), "Latest resets anchor");
            next.back();
            check(next.state().screen == NativeInboxController.Screen.SEARCH
                    && next.state().results == matches, "Latest still returns to results");
            next.setMessageQuery(new String(new char[257]).replace((char) 0, 'é'));
            next.submitSearch();
            settle();
            check(next.state().results.error == NativeInbox.Error.INVALID_REQUEST
                    && next.state().results.rows.isEmpty(), "oversized UTF-8 query receives a typed error");
            next.setMessageQuery("BODY");
            next.submitSearch();
            settle();
            check(next.state().results.rows.size() == 1
                    && "mid.peer".equals(next.state().results.rows.get(0).id), "non-head-only query recovers");
            next.openResult(next.state().results.rows.get(0));
            settle();

            active.clear();
            next.refreshHistory();
            awaitWorker();
            next.setBinding(path, "8");
            check(!next.restoreState(saved), "wrong account rejects the saved history");
            settle();
            check(next.state().threads.error == NativeInbox.Error.READ_FAILED,
                    "wrong account receives a generic storage failure");
            check(!active.isEmpty(), "replacement listener received state");
            for (NativeInboxController.State state : active) {
                check(state.threads.rows.isEmpty() && state.history.rows.isEmpty() && state.selectedThreadId == null
                        && state.history.nextCursor == null && state.history.newerCursor == null
                        && state.selectedMessageId == null
                        && state.results.rows.isEmpty() && state.messageQuery.isEmpty(),
                        "rebound listener receives no prior data");
            }
        }
    }

    private void check(boolean passed, String message) {
        assertions++;
        if (!passed) throw new AssertionError(message);
    }

    public static void main(String[] args) throws Exception {
        if (args.length != 1) throw new AssertionError("expected one fixture database path");
        NativeInboxIntegrationTest test = new NativeInboxIntegrationTest();
        try {
            test.run(args[0]);
            test.nestedSearch(args[0]);
            test.compose(args[0]);
            test.competingEditors(args[0]);
            System.out.println("NativeInboxIntegrationTest: " + test.assertions + " assertions passed");
        } finally {
            test.worker.shutdownNow();
        }
    }
}
