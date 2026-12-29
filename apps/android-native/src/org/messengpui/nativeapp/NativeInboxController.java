package org.messengpui.nativeapp;

import android.os.Handler;
import android.os.Looper;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Locale;
import java.util.Objects;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.Executor;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.ScheduledThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.Future;
import java.util.concurrent.FutureTask;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;
import java.util.function.Function;
import java.util.function.Supplier;

import org.messengpui.nativeapp.NativeInboxActivity.Write;
import org.messengpui.nativeapp.NativeInboxCompose.Reply;

/** Lifecycle and paging state for the separate, local-only inbox reader. */
final class NativeInboxController implements AutoCloseable {
    static final int DEFAULT_PAGE_SIZE = 50;
    /** The most rows the native reader returns at once. */
    private static final int DEEP_PAGE_SIZE = 100;
    /** How many of its newest rows a window tries to read from again. */
    private static final int WINDOW_ANCHORS = 8;
    /** New rows among those shown that a refresh reads past to get back to where the reader is. */
    private static final int MOST_BETWEEN = 2000;

    enum Screen { THREADS, SEARCH, HISTORY }

    /**
     * Which saved chats the thread screen lists. The folders hold what Chats leaves out, apart from
     * hidden chats. The code is the one the native reader accepts.
     */
    enum ThreadList {
        CHATS(0, "Chats", ""),
        REQUESTS(1, "Message requests", "No message requests"),
        SPAM(2, "Spam", "No spam messages"),
        ARCHIVED(3, "Archived", "No archived chats."),
        /** Not a folder: the chats of Chats that are unread or marked unread. */
        UNREAD(4, "Unread", "No unread chats");

        final int code;
        final String title, empty;

        ThreadList(int code, String title, String empty) {
            this.code = code;
            this.title = title;
            this.empty = empty;
        }
    }

    interface Reader {
        /** True when this source offers no local composition, reactions or read markers. */
        default boolean readOnly() { return false; }

        // A read-only data source need not offer a writable composition store.
        default NativeInboxCompose.Store compose(String path, String account, String threadId,
                Executor mainExecutor) { return null; }

        default NativeInboxActivity.Store activity(String path, String account, Executor mainExecutor) {
            return null;
        }

        /** The way to send into a supported chat from this source, or null when it cannot send. */
        default NativeSendFlow.Sender sender() { return null; }

        Future<NativeInbox.Page> readThreads(String path, String account, String cursor, int limit);

        /** A folder list, newest activity first. Only a read-only source is asked for one. */
        default Future<NativeInbox.Page> readList(
                String path, String account, ThreadList list, String cursor, int limit) {
            throw new UnsupportedOperationException();
        }

        /** A source with full chat search returns already-filtered pages. */
        default boolean searchesChats() { return false; }
        default Future<NativeInbox.Page> searchChats(String path, String account, String filter, String cursor, int limit) {
            throw new UnsupportedOperationException();
        }

        Future<NativeInbox.Page> readHistory(
                String path, String account, String threadId, String cursor, int limit);

        Future<NativeInbox.Page> readNewerHistory(
                String path, String account, String threadId, String cursor, int limit);

        Future<NativeInbox.Page> searchMessages(
                String path, String account, String query, String cursor, int limit);

        Future<NativeInbox.Page> searchThread(
                String path, String account, String thread, String query, String cursor, int limit);

        Future<NativeInbox.Page> readFromMessage(
                String path, String account, String threadId, String messageId, int limit);
    }

    interface Listener {
        void onState(State state);
    }

    /** A saved position in latest history. Keep a pending row by its local key, or a
     * received row by its immutable page index. Null means follow the newest row. */
    static final class HistoryPosition {
        final String clientId;
        final int receivedIndex, top;

        HistoryPosition(String clientId, int receivedIndex, int top) {
            this.clientId = clientId;
            this.receivedIndex = receivedIndex;
            this.top = top;
        }
    }

    /** Snapshots share immutable rows across viewport, loading and navigation changes. */
    static final class Pane {
        static final Pane EMPTY = new Pane(Collections.emptyList(), null, null, 0, false,
                NativeInbox.Error.NONE, false, false, 0, 0, 0, false);
        final List<NativeInbox.Message> rows;
        final String nextCursor, newerCursor;
        // A match starts at row zero and moves down only when newer pages arrive.
        final int newerCount;
        final boolean loaded;
        final NativeInbox.Error error;
        final boolean retryNewer, retryRefresh;
        final int firstVisible, topOffsetPx;
        // All continuations share the first read's high-water mark, even after inserts.
        final long generation;
        final boolean paged;

        private Pane(List<NativeInbox.Message> rows, String nextCursor, String newerCursor,
                int newerCount, boolean loaded, NativeInbox.Error error, boolean retryNewer,
                boolean retryRefresh, int firstVisible, int topOffsetPx, long generation, boolean paged) {
            this.rows = rows;
            this.nextCursor = nextCursor;
            this.newerCursor = newerCursor;
            this.newerCount = newerCount;
            this.loaded = loaded;
            this.error = error;
            this.retryNewer = retryNewer;
            this.retryRefresh = retryRefresh;
            this.firstVisible = firstVisible;
            this.topOffsetPx = topOffsetPx;
            this.generation = generation;
            this.paged = paged;
        }

        Pane at(int position, int top) {
            if (firstVisible == position && topOffsetPx == top) return this;
            return new Pane(rows, nextCursor, newerCursor, newerCount, loaded, error,
                    retryNewer, retryRefresh, position, top, generation, paged);
        }

        // History already includes every newer row. Inspect at most one page on
        // the UI thread, keeping the loaded blocks and their original cursor.
        Pane atReply(String thread, String id, int pageSize) {
            for (int i = 0; i < Math.min(pageSize, rows.size()); i++) {
                NativeInbox.Message item = rows.get(i);
                if (item.id.equals(id) && item.threadId.equals(thread)) {
                    return new Pane(rows, nextCursor, null, i, true, NativeInbox.Error.NONE,
                            false, false, i, 0, generation, paged);
                }
            }
            return EMPTY;
        }

        /** The same rows with the message the pane was opened on at this place among them. */
        Pane anchoredAt(int index) {
            return new Pane(rows, nextCursor, newerCursor, index, loaded, error,
                    retryNewer, retryRefresh, firstVisible, topOffsetPx, generation, paged);
        }

        int indexOf(String id) {
            for (int i = 0; i < rows.size(); i++) if (rows.get(i).id.equals(id)) return i;
            return -1;
        }

        Pane withRows(List<NativeInbox.Message> value) {
            return new Pane(value, nextCursor, newerCursor, newerCount, loaded, error,
                    retryNewer, retryRefresh, firstVisible, topOffsetPx, generation, paged);
        }

        Pane withError(NativeInbox.Error value, boolean newer, boolean refresh) {
            if (error == value && retryNewer == newer && retryRefresh == refresh) return this;
            return new Pane(rows, nextCursor, newerCursor, newerCount, loaded, value,
                    newer, refresh, firstVisible, topOffsetPx, generation, paged);
        }

        Pane merge(NativeInbox.Page page, String filter, boolean newer) {
            return merge(page, filter, newer, generation);
        }

        private Pane merge(NativeInbox.Page page, String filter, boolean newer, long readGeneration) {
            if (!page.isSuccess()) return withError(page.error, newer, false);
            if (newer) {
                int added = page.messages.size();
                return new Pane(NativeInboxRows.join(rows, page.messages, true), nextCursor, page.newerCursor,
                        newerCount + added, true, NativeInbox.Error.NONE, false, false,
                        firstVisible + added, topOffsetPx, generation, true);
            }
            List<NativeInbox.Message> additions = page.messages;
            String needle = filter.trim().toLowerCase(Locale.ROOT);
            if (!needle.isEmpty()) {
                List<NativeInbox.Message> matches = new ArrayList<>();
                for (NativeInbox.Message message : page.messages) {
                    if (contains(message.id, needle) || contains(message.threadId, needle)
                            || contains(message.title, needle)
                            || contains(message.senderId, needle) || contains(message.senderName, needle)
                            || contains(message.body, needle)) {
                        matches.add(message);
                    }
                }
                additions = Collections.unmodifiableList(matches);
            }
            return new Pane(NativeInboxRows.join(rows, additions, false), page.nextCursor,
                    loaded ? newerCursor : page.newerCursor, newerCount, true,
                    NativeInbox.Error.NONE, false, false, firstVisible, topOffsetPx,
                    loaded ? generation : readGeneration, loaded);
        }

        private static boolean contains(String value, String needle) {
            return value != null && value.toLowerCase(Locale.ROOT).contains(needle);
        }

        Pane withPreview(String thread, NativeInbox.Preview preview) {
            if (preview == null) return this;
            for (int i = 0; i < rows.size(); i++) {
                NativeInbox.Message old = rows.get(i);
                if (!old.threadId.equals(thread)) continue;
                if (old.preview != null && old.preview.revision >= preview.revision) return this;
                NativeInbox.Message updated = old.with(preview, old.activity);
                return replacing(i, updated);
            }
            return this;
        }

        private Pane replacing(int index, NativeInbox.Message message) {
            return new Pane(NativeInboxRows.replace(rows, index, message), nextCursor, newerCursor,
                    newerCount, loaded, error, retryNewer, retryRefresh, firstVisible, topOffsetPx,
                    generation, paged);
        }

        Pane withActivity(Write write, boolean marker) {
            NativeInbox.Activity current = write.result().current;
            for (int i = 0; i < rows.size(); i++) {
                NativeInbox.Message old = rows.get(i);
                if (!old.id.equals(write.row.id) || !old.threadId.equals(write.row.threadId)) continue;
                NativeInbox.Activity previous = old.activity;
                if (marker ? previous.readRevision >= current.readRevision
                        : previous.reactionRevision >= current.reactionRevision) return this;
                NativeInbox.Activity updated = marker
                        ? new NativeInbox.Activity(previous.reactionRevision, previous.reaction,
                                current.readRevision, current.read)
                        : new NativeInbox.Activity(current.reactionRevision, current.reaction,
                                previous.readRevision, previous.read);
                return replacing(i, old.with(old.preview, updated));
            }
            return this;
        }
    }

    /** Immutable state snapshot. The account and path stay outside the view. */
    static final class State {
        final long revision;
        final Object binding;
        final Screen screen;
        final ThreadList list;
        final String query, messageQuery;
        final boolean submitted, returnToSearch;
        final String selectedThreadId, selectedMessageId, searchThreadId;
        /** Stable throughout one visit, even if seeing the head clears the badge. */
        final String firstUnread;
        final Pane threads, results, history;
        /** The server part of the search, or null. {@link #results} already includes it. */
        final ServerSearch server;
        final boolean loading, closed, updatesAvailable;
        final boolean viewingReply;
        final boolean savingActivity;
        final int activityStatus;
        final long activityVersion;

        private State(NativeInboxController owner) {
            revision = ++owner.revision;
            binding = owner.binding;
            screen = owner.screen;
            list = owner.list;
            query = owner.query;
            messageQuery = owner.messageQuery;
            submitted = owner.submitted;
            returnToSearch = screen == Screen.HISTORY && owner.returnToSearch;
            selectedThreadId = screen == Screen.HISTORY ? owner.historyThreadId : null;
            selectedMessageId = screen == Screen.HISTORY ? owner.historyMessageId : null;
            firstUnread = owner.firstUnread;
            viewingReply = owner.replyOrigin != null;
            searchThreadId = owner.origin == null ? null : owner.origin.thread;
            threads = owner.threads;
            results = owner.shownResultsLocked();
            history = owner.history;
            server = owner.server;
            loading = owner.request != null;
            closed = owner.closed;
            savingActivity = owner.write != null;
            activityStatus = owner.activityStatus;
            activityVersion = owner.activityVersion;
            updatesAvailable = !closed && active().loaded && active().generation != owner.changes.revision();
        }

        Pane active() {
            return screen == Screen.THREADS ? threads : screen == Screen.SEARCH ? results : history;
        }
    }

    // A conversation search keeps one return point. Its query and hits must not
    // replace the global search that may have led to this conversation.
    private static final class SearchOrigin {
        final String thread, query;
        final boolean submitted, returnToSearch;
        final Pane history, results;
        final HistoryPosition position;

        SearchOrigin(NativeInboxController owner) {
            thread = owner.historyThreadId;
            query = owner.messageQuery;
            submitted = owner.submitted;
            returnToSearch = owner.returnToSearch;
            position = owner.position;
            history = owner.history;
            results = owner.results;
        }

        SearchOrigin(SearchOrigin from, Write pending, boolean marker) {
            thread = from.thread;
            query = from.query;
            submitted = from.submitted;
            returnToSearch = from.returnToSearch;
            position = from.position;
            history = from.history.withActivity(pending, marker);
            results = marker ? from.results : from.results.withActivity(pending, false);
        }
    }

    /** In-memory view restoration token. It is accepted only for the same explicit binding. */
    static final class SavedState {
        private final String path, account, historyThreadId, historyMessageId, reminder;
        // Keep this binding's revision clock alive during the gap between Activities.
        private final NativeInbox.Changes changes;
        private final State snapshot;
        private final NativeInboxEditor editor;
        private final HistoryPosition position;
        private final Write write;
        private final SearchOrigin origin;
        private final Pane replyOrigin, chats, results;
        private final ServerSearch server;
        private final boolean matchWasVisible;
        private final boolean menuTab;

        private SavedState(NativeInboxController owner, boolean matchWasVisible) {
            menuTab = owner.menuTab;
            this.matchWasVisible = matchWasVisible;
            path = owner.path;
            account = owner.account;
            changes = owner.changes;
            historyThreadId = owner.historyThreadId;
            historyMessageId = owner.historyMessageId;
            reminder = owner.reminder;
            snapshot = owner.state;
            editor = owner.editor;
            position = owner.position;
            write = owner.write;
            origin = owner.origin;
            replyOrigin = owner.replyOrigin;
            chats = owner.chats;
            results = owner.results;
            server = owner.server;
        }
    }

    private static final class Request {
        /** Reads the page at a cursor, or the first page at null. */
        final Function<String, Future<NativeInbox.Page>> read;
        final String cursor;
        final boolean newer, refresh;
        /** A refresh reads on until it has this many rows, so the reader keeps their place. */
        final int depth;
        /** And until it is back at the oldest row shown, as new rows may stand between, or 0. */
        final long back;
        final long generation;
        final BooleanSupplier stillAtTop;
        FutureTask<Void> waiter;
        Future<?> delayed;
        Future<NativeInbox.Page> pageFuture;

        Request(Function<String, Future<NativeInbox.Page>> read, String cursor, Change type, long generation,
                BooleanSupplier stillAtTop, int depth, long back) {
            this.read = read;
            this.back = back;
            this.cursor = cursor;
            this.depth = depth;
            newer = type == Change.READ_NEWER;
            refresh = type == Change.REFRESH;
            this.generation = generation;
            this.stillAtTop = stillAtTop;
        }
    }

    private enum Change { IGNORE, RENDER, READ, READ_NEWER, REFRESH, FILTER }
    private final Object lock = new Object();
    private final Reader reader;
    private final Executor worker;
    private final Executor mainExecutor;
    private final ExecutorService ownedWorker;
    private final int pageSize;

    private String path, account;
    private Object binding = new Object();
    private NativeInbox.Changes changes;
    private final Runnable onInsert = this::queueInsert;
    private boolean insertQueued;
    private Screen screen = Screen.THREADS;
    private String query = "", messageQuery = "";
    private boolean submitted, returnToSearch;
    private String historyThreadId, historyMessageId;
    private String firstUnread, reminder;
    private SearchOrigin origin;
    // The same editor and its position stay attached to the original history.
    // The quoted source is read-only and can never open a nested quote.
    private Pane replyOrigin;
    /** A message the reader is removing from a signed-in window, which the window may do without. */
    private String released;
    private boolean restoreVisibleMatch;
    private NativeInboxEditor editor;
    private HistoryPosition position;
    private Pane threads = Pane.EMPTY, results = Pane.EMPTY, history = Pane.EMPTY;
    // Server matches of the search. Never written into `results`.
    private ServerSearch server;
    private List<NativeInbox.Message> mergedSaved, mergedHits, merged;
    // `threads` is the list on show. While it is a folder, Chats waits here with its place.
    private ThreadList list = ThreadList.CHATS;
    /** The Menu tab is the chosen one. The screen's alone, kept here so that it is saved with the place. */
    private boolean menuTab;

    boolean menuTab() { return menuTab; }

    void menuTab(boolean chosen) { menuTab = chosen; }
    private Pane chats = Pane.EMPTY;
    private long revision;
    private boolean closed;
    // Only the visible screen reads. Identity retires even a queued completion for
    // a route, binding, cursor or query that has since been selected again.
    private Request request;
    private Write write;
    private final Consumer<Write> onActivity = this::finishActivity;
    private int activityStatus;
    private long activityVersion;
    private Listener listener;
    private volatile State state;

    NativeInboxController(String path, String account, Listener listener) {
        this(path, account, new NativeReader(), newWorker(), mainLooperExecutor(),
                DEFAULT_PAGE_SIZE, listener, true);
    }

    /** Controller over a custom reader, with its own worker (released by {@link #close}). */
    static NativeInboxController forReader(String path, String account, Reader reader, Listener listener) {
        return new NativeInboxController(path, account, reader, newWorker(), mainLooperExecutor(),
                DEFAULT_PAGE_SIZE, listener, true);
    }

    boolean readOnly() { return reader.readOnly(); }

    /**
     * Reads the newest messages of a chat that is not opened, for a look at them. Nothing else changes, here or
     * for anyone else. {@code ready} is told null when they cannot be read.
     */
    void look(String thread, int limit, Consumer<List<NativeInbox.Message>> ready) {
        String file = path, owner = account;
        Runnable read = () -> {
            List<NativeInbox.Message> found = null;
            try {
                NativeInbox.Page page = reader.readHistory(file, owner, thread, null, limit).get();
                if (page != null && page.isSuccess()) found = page.messages;
            } catch (InterruptedException stopping) {
                Thread.currentThread().interrupt();
            } catch (ExecutionException | RuntimeException unreadable) { /* Told as null. */ }
            List<NativeInbox.Message> rows = found;
            mainExecutor.execute(() -> ready.accept(rows));
        };
        try { worker.execute(read); }
        catch (RejectedExecutionException closing) { /* The screen is going away. */ }
    }

    /** Web sender IDs share the signed-in account namespace. Demo IDs are opaque. */
    boolean fromOwner(NativeInbox.Message row) { return isOwner(row.senderId); }

    boolean isOwner(String senderId) {
        synchronized (lock) {
            return reader.readOnly() && account != null && account.equals(senderId);
        }
    }

    NativeSendFlow.Sender sender() { return reader.sender(); }

    NativeInboxController(String path, String account, Reader reader, Executor worker,
            Executor mainExecutor, int pageSize, Listener listener) {
        this(path, account, reader, worker, mainExecutor, pageSize, listener, false);
    }

    private NativeInboxController(String path, String account, Reader reader, Executor worker,
            Executor mainExecutor, int pageSize, Listener listener, boolean ownsWorker) {
        if (reader == null || worker == null || mainExecutor == null) {
            throw new NullPointerException("reader and executors are required");
        }
        this.path = path;
        this.account = account;
        this.reader = reader;
        this.worker = worker;
        this.mainExecutor = mainExecutor;
        this.pageSize = pageSize;
        this.listener = listener;
        this.ownedWorker = ownsWorker ? (ExecutorService) worker : null;
        synchronized (lock) {
            changes = NativeInbox.Changes.observe(path, account, onInsert);
            state = new State(this);
        }
    }

    private static ExecutorService newWorker() {
        ScheduledThreadPoolExecutor worker = new ScheduledThreadPoolExecutor(1, task -> {
            Thread thread = new Thread(task, "messenger-inbox-controller");
            thread.setDaemon(true);
            return thread;
        });
        worker.setRemoveOnCancelPolicy(true);
        return worker;
    }

    private static Executor mainLooperExecutor() {
        Handler handler = new Handler(Looper.getMainLooper());
        return task -> {
            if (!handler.post(task)) {
                throw new RejectedExecutionException("main looper is not accepting work");
            }
        };
    }

    static final class NativeReader implements Reader {
        @Override public NativeInboxActivity.Store activity(String path, String account, Executor ui) {
            return NativeInboxActivity.bind(path, account, ui);
        }

        @Override public NativeInboxCompose.Store compose(String path, String account,
                String threadId, Executor mainExecutor) {
            return NativeInboxCompose.bind(path, account, threadId, mainExecutor);
        }

        @Override
        public Future<NativeInbox.Page> readThreads(
                String path, String account, String cursor, int limit) {
            return NativeInbox.readThreads(path, account, cursor, limit);
        }

        @Override
        public Future<NativeInbox.Page> readHistory(
                String path, String account, String threadId, String cursor, int limit) {
            return NativeInbox.readHistory(path, account, threadId, cursor, limit);
        }

        @Override public Future<NativeInbox.Page> readNewerHistory(
                String path, String account, String threadId, String cursor, int limit) {
            return NativeInbox.readNewerHistory(path, account, threadId, cursor, limit);
        }

        @Override public Future<NativeInbox.Page> searchMessages(
                String path, String account, String query, String cursor, int limit) {
            return NativeInbox.searchMessages(path, account, query, cursor, limit);
        }

        @Override public Future<NativeInbox.Page> searchThread(
                String path, String account, String thread, String query, String cursor, int limit) {
            return NativeInbox.searchThread(path, account, thread, query, cursor, limit);
        }

        @Override public Future<NativeInbox.Page> readFromMessage(
                String path, String account, String threadId, String messageId, int limit) {
            return NativeInbox.readFromMessage(path, account, threadId, messageId, limit);
        }
    }

    State state() { return state; }

    /** A choice can come only from a received row on the active route. Bind the
     * exact object so a retired action cannot target a newer row at that index. */
    boolean changeActivity(State visible, NativeInbox.Message row, int choice) {
        if (row == null || choice < 0 || choice > NativeInboxActivity.MARK_UNREAD) return false;
        Write pending;
        State changed;
        synchronized (lock) {
            if (closed || visible != state || write != null || request != null || screen == Screen.SEARCH
                    || !activeLocked().rows.contains(row)) return false;
            boolean marker = NativeInboxActivity.marker(choice);
            if (marker && screen == Screen.HISTORY && (historyMessageId != null
                    || NativeInboxRows.head(history.rows) < 0
                    || history.rows.get(NativeInboxRows.head(history.rows)) != row
                    || choice != NativeInboxActivity.MARK_READ)) return false;
            if (!marker && screen != Screen.HISTORY) return false;
            NativeInboxActivity.Store store = reader.activity(path, account, mainExecutor);
            if (store == null) return false;
            write = pending = new Write(row, choice, store);
            pending.observe(onActivity);
            activityStatus = NativeInboxActivity.OK;
            state = changed = new State(this);
        }
        pending.start();
        emit(changed);
        return true;
    }

    private void finishActivity(Write pending) {
        change(() -> {
            if (write != pending) return Change.IGNORE;
            applyActivityLocked(pending);
            return Change.RENDER;
        });
    }

    private void applyActivityLocked(Write pending) {
        pending.detach(onActivity);
        write = null;
        activityVersion++;
        activityStatus = pending.result().status;
        if (pending.result().current == null) return;
        boolean marker = NativeInboxActivity.marker(pending.choice);
        threads = threads.withActivity(pending, marker);
        if (pending.row.threadId.equals(historyThreadId) && (!marker || historyMessageId == null)) {
            history = history.withActivity(pending, marker);
        }
        if (!marker) results = results.withActivity(pending, false);
        if (origin != null) origin = new SearchOrigin(origin, pending, marker);
        if (replyOrigin != null) replyOrigin = replyOrigin.withActivity(pending, marker);
    }

    private void detachActivityLocked() {
        if (write != null) write.detach(onActivity);
        write = null;
        activityStatus = NativeInboxActivity.OK;
    }

    // Only the main loop owns the live editor. The immutable state handed to listeners
    // contains neither credentials nor mutable draft text. A new binding gets a new store.
    NativeInboxEditor editorFor(State visible) {
        synchronized (lock) {
            if (closed || visible != state || screen != Screen.HISTORY || historyMessageId != null
                    || !history.loaded || history.rows.isEmpty()) return null;
            if (editor == null) {
                NativeInboxCompose.Store store = reader.compose(path, account, historyThreadId, mainExecutor);
                if (store != null) editor = new NativeInboxEditor(store);
            }
            return editor;
        }
    }

    HistoryPosition historyPosition(State visible) {
        synchronized (lock) {
            return state == visible && screen == Screen.HISTORY && historyMessageId == null
                    ? position : null;
        }
    }

    void saveHistoryPosition(State visible, HistoryPosition value) {
        synchronized (lock) {
            if (!closed && state == visible && screen == Screen.HISTORY && historyMessageId == null) {
                position = value;
            }
        }
    }

    private void queueInsert() {
        synchronized (lock) {
            if (closed || insertQueued) return;
            insertQueued = true;
        }
        try {
            mainExecutor.execute(() -> change(() -> {
                insertQueued = false;
                // Recheck the current binding. A queued notification may predate a rebind.
                Pane pane = activeLocked();
                // A live read may have collided with a save. A subsequent commit
                // is a new reason to read even if the failed refresh left the
                // updates flag set. Keep search windows and local snapshots still.
                if (reader.readOnly() && request == null && screen != Screen.SEARCH
                        && historyMessageId == null && pane.generation != changes.revision()
                        && (pane.error == NativeInbox.Error.READ_FAILED || pane.error == NativeInbox.Error.BUSY)) {
                    if (!pane.loaded) return Change.READ;
                    setPaneLocked(screen, pane.withError(NativeInbox.Error.NONE, false, false));
                    return Change.RENDER; // Let the view choose depth from its current scroll position.
                }
                return pane.loaded && pane.generation != changes.revision() && !state.updatesAvailable
                        ? Change.RENDER : Change.IGNORE;
            }));
        } catch (RejectedExecutionException ignored) {
            synchronized (lock) { insertQueued = false; }
        }
    }

    void setListener(Listener listener) {
        change(() -> {
            this.listener = listener;
            return Change.RENDER;
        });
    }

    void start() {
        change(() -> screen == Screen.THREADS && !threads.loaded && request == null
                ? Change.READ : Change.IGNORE);
    }

    void setBinding(String path, String account) {
        change(() -> {
            if (Objects.equals(this.path, path) && Objects.equals(this.account, account)) {
                return Change.IGNORE;
            }
            cancelLocked();
            changes.remove(onInsert);
            detachActivityLocked();
            this.path = path;
            this.account = account;
            binding = new Object();
            restoreVisibleMatch = false;
            editor = null;
            position = null;
            changes = NativeInbox.Changes.observe(path, account, onInsert);
            screen = Screen.THREADS;
            query = messageQuery = "";
            submitted = returnToSearch = false;
            historyThreadId = historyMessageId = null;
            firstUnread = reminder = null;
            origin = null;
            replyOrigin = null;
            list = ThreadList.CHATS;
            menuTab = false;
            threads = results = history = chats = Pane.EMPTY;
            forgetServerLocked();
            return Change.READ;
        });
    }

    /** Each query owns its first page and its continuations. */
    void setQuery(String value) {
        String next = value == null ? "" : value;
        change(() -> {
            // The filter belongs to Chats. A folder list has no search box.
            if (list != ThreadList.CHATS || query.equals(next)) return Change.IGNORE;
            query = next;
            threads = Pane.EMPTY;
            boolean resume = screen == Screen.HISTORY && request != null;
            if (screen != Screen.THREADS && !resume) return Change.RENDER;
            // A history replacement has no dependency on the hidden thread filter.
            // Keep its viewport guard and the read that is already in flight.
            if (resume && request.refresh) return Change.RENDER;
            Change restart = resume && request.newer ? Change.READ_NEWER : Change.READ;
            cancelLocked();
            if (!resume && reader.searchesChats() && hasQueryText(query)) return Change.FILTER;
            return restart;
        });
    }

    /** Open a folder from Chats. Chats keeps its rows and scroll position for Back. */
    void showList(ThreadList next) {
        change(() -> {
            if (next == null || next == ThreadList.CHATS || list != ThreadList.CHATS
                    || screen != Screen.THREADS || !reader.readOnly()) return Change.IGNORE;
            cancelLocked();
            chats = threads;
            threads = Pane.EMPTY;
            list = next;
            return navigateLocked(Screen.THREADS);
        });
    }

    void showSearch() {
        change(() -> {
            if (screen != Screen.THREADS || list != ThreadList.CHATS) return Change.IGNORE;
            return navigateLocked(Screen.SEARCH);
        });
    }

    void openReply(State visible, Reply target) {
        change(() -> {
            if (state != visible || screen != Screen.HISTORY || historyMessageId != null && !reader.readOnly()
                    || target == null || !history.loaded) return Change.IGNORE;
            if (reader.readOnly()) {
                boolean visibleQuote = false;
                for (NativeInbox.Message row : history.rows) {
                    if (row.reply == target && historyThreadId.equals(row.threadId)) { visibleQuote = true; break; }
                }
                if (!visibleQuote) return Change.IGNORE;
            } else if (editor == null || !editor.ownsReply(target)) return Change.IGNORE;
            // A quote inside a window moves the window. Back still leads where it did before.
            if (historyMessageId == null) {
                replyOrigin = history;
                history = history.atReply(historyThreadId, target.id, pageSize);
            } else history = Pane.EMPTY;
            historyMessageId = target.id;
            return navigateLocked(Screen.HISTORY);
        });
    }

    private void restoreReplyLocked() {
        history = replyOrigin;
        replyOrigin = null;
        historyMessageId = null;
    }

    void findInConversation(State visible) {
        change(() -> {
            if (visible != state || screen != Screen.HISTORY || historyMessageId != null || origin != null
                    || !history.loaded || history.rows.isEmpty() || editor != null && !editor.canLeave()) {
                return Change.IGNORE;
            }
            origin = new SearchOrigin(this);
            messageQuery = "";
            results = Pane.EMPTY;
            submitted = false;
            forgetServerLocked();
            return navigateLocked(Screen.SEARCH);
        });
    }

    private void restoreOriginLocked() {
        retireEditorLocked();
        historyThreadId = origin.thread;
        historyMessageId = null;
        history = origin.history;
        position = origin.position;
        messageQuery = origin.query;
        results = origin.results;
        submitted = origin.submitted;
        returnToSearch = origin.returnToSearch;
        origin = null;
        forgetServerLocked();
    }

    /** Edits retire old results immediately. Only an explicit submission scans the store. */
    void setMessageQuery(String value) {
        String next = value == null ? "" : value;
        change(() -> {
            if (screen != Screen.SEARCH || messageQuery.equals(next)) return Change.IGNORE;
            cancelLocked();
            messageQuery = next;
            submitted = false;
            results = Pane.EMPTY;
            // A trailing space asks the server nothing new.
            if (server != null && !server.query.equals(ServerSearch.wanted(next))) forgetServerLocked();
            return Change.RENDER;
        });
    }

    /** Records a request just made for the search on show. False when the screen has moved on. */
    boolean serverStarted(ServerSearch next) {
        return change(() -> {
            if (screen != Screen.SEARCH || !(origin == null ? "" : origin.thread).equals(next.thread)
                    || !next.query.equals(ServerSearch.wanted(messageQuery))) return Change.IGNORE;
            server = next;
            return Change.RENDER;
        });
    }

    /** Replaces the server search {@code from} with what became of it, unless it has been replaced or closed. */
    void serverUpdated(ServerSearch from, ServerSearch next) {
        change(() -> {
            if (server != from || next == from) return Change.IGNORE;
            server = next;
            return Change.RENDER;
        });
    }

    private void forgetServerLocked() {
        server = null;
        mergedSaved = mergedHits = merged = null;
    }

    // The same list object for the same parts, so that the view can tell what changed.
    private Pane shownResultsLocked() {
        if (server == null || server.hits.isEmpty() || !submitted || !results.loaded) {
            return results;
        }
        if (mergedSaved != results.rows || mergedHits != server.hits) {
            mergedSaved = results.rows;
            mergedHits = server.hits;
            merged = ServerSearch.merge(mergedSaved, mergedHits);
        }
        return results.withRows(merged);
    }

    void submitSearch() {
        change(() -> {
            if (screen != Screen.SEARCH || request != null || !hasQueryText(messageQuery)) {
                return Change.IGNORE;
            }
            submitted = true;
            results = Pane.EMPTY;
            return Change.READ;
        });
    }

    // Match Rust str::trim's Unicode whitespace, keeping the raw text for the cursor.
    static boolean hasQueryText(String value) {
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            if (!Character.isSpaceChar(c) && (c < '\t' || c > '\r') && c != '\u0085') return true;
        }
        return false;
    }

    /** A list tap may start at the first unread message. Notification and direct opens stay at the end. */
    void openChat(NativeInbox.Message row) {
        if (!reader.readOnly() || row.firstUnread == null || row.unread <= 0) {
            openThread(row.threadId);
            return;
        }
        change(() -> {
            if (screen != Screen.THREADS || !threads.rows.contains(row)) return Change.IGNORE;
            // A cached history from a prior visit can predate an unread arrival.
            history = Pane.EMPTY;
            position = null;
            Change next = openLocked(row.threadId, row.unread > pageSize ? row.firstUnread : null, false);
            firstUnread = row.firstUnread;
            return next;
        });
    }

    void openThread(String threadId) {
        change(() -> {
            if (threadId == null) return Change.IGNORE;
            if (historyMessageId != null) firstUnread = null;
            boolean fromReply = replyOrigin != null;
            if (fromReply) restoreReplyLocked();
            if (origin != null) {
                restoreOriginLocked();
                if (threadId.equals(historyThreadId)) {
                    returnToSearch = false;
                    return navigateLocked(Screen.HISTORY);
                }
            }
            if (fromReply && threadId.equals(historyThreadId)) {
                returnToSearch = false;
                return navigateLocked(Screen.HISTORY);
            }
            return openLocked(threadId, null, false);
        });
    }

    void openResult(NativeInbox.Message match) {
        change(() -> {
            // A detached or recycled result must never become a navigation target.
            if (screen != Screen.SEARCH || match == null || match.id == null
                    || origin != null && !origin.thread.equals(match.threadId)
                    || !offersLocked(match)) return Change.IGNORE;
            if (match.serverMatch == NativeInbox.Message.MATCH_CHAT) return openLocked(match.threadId, null, true);
            return openLocked(match.threadId, match.id, true);
        });
    }

    /** The results may have been read again since: the same match can be another row by now. */
    private boolean offersLocked(NativeInbox.Message match) {
        for (NativeInbox.Message row : shownResultsLocked().rows) {
            if (row == match || reader.readOnly() && row.id.equals(match.id) && row.threadId.equals(match.threadId)) return true;
        }
        return false;
    }

    /** A notification can outlive the saved row. Come back at the end if it has vanished. */
    void openReminder(String thread, String id) {
        change(() -> {
            if (thread == null || id == null || !reader.readOnly()) return Change.IGNORE;
            if (replyOrigin != null) restoreReplyLocked();
            if (origin != null) restoreOriginLocked();
            firstUnread = null;
            history = Pane.EMPTY;
            historyMessageId = null;
            Change next = openLocked(thread, id, false);
            reminder = id;
            return next;
        });
    }

    /** Opens a chat at one saved message, as a search result does. */
    void showMessage(String threadId, String messageId) {
        change(() -> {
            if (threadId == null || messageId == null || editor != null && !editor.canLeave()) return Change.IGNORE;
            if (replyOrigin != null) restoreReplyLocked();
            if (origin != null) restoreOriginLocked();
            // From the open chat of a signed-in account, Back returns to where the reader was.
            if (reader.readOnly() && screen == Screen.HISTORY && historyMessageId == null && history.loaded
                    && threadId.equals(historyThreadId)) {
                replyOrigin = history;
                historyMessageId = messageId;
                history = Pane.EMPTY;
                return navigateLocked(Screen.HISTORY);
            }
            return openLocked(threadId, messageId, false);
        });
    }

    /**
     * Leaves a window for the newest message of its chat, after a send or on request. In the chat
     * itself only the saved place is forgotten: scrolling there is the view's part.
     */
    void showNewest() {
        change(() -> {
            if (screen != Screen.HISTORY) return Change.IGNORE;
            position = null;
            if (historyMessageId != null) firstUnread = null;
            if (replyOrigin != null) {
                restoreReplyLocked();
                return navigateLocked(Screen.HISTORY);
            }
            return historyMessageId == null ? Change.IGNORE
                    : openLocked(historyThreadId, null, returnToSearch);
        });
    }

    /**
     * A signed-in window that has been read down to the newest message is the chat itself from
     * there: the same rows, now following changes at their end.
     */
    void becomeLive(State visible) {
        change(() -> {
            if (visible != state || !reader.readOnly() || screen != Screen.HISTORY || historyMessageId == null
                    || request != null || !history.loaded || history.newerCursor != null || endsEarly()
                    || history.error != NativeInbox.Error.NONE
                    || history.generation != changes.revision()) return Change.IGNORE;
            historyMessageId = null;
            replyOrigin = null;
            position = null;
            history = history.anchoredAt(0);
            return Change.RENDER;
        });
    }

    /** The reader is removing this message: a window opened on it goes on without it. */
    void release(String messageId) {
        synchronized (lock) { released = messageId; }
    }

    void showLatest() {
        change(() -> screen == Screen.HISTORY && historyMessageId != null && replyOrigin == null
                ? openLocked(historyThreadId, null, returnToSearch) : Change.IGNORE);
    }

    // Opening the menu must not load or change the draft. The returned action
    // belongs only to this immutable page and is consumed by leaving it.
    Runnable replyFromSearch(State visible, NativeInbox.Message row) {
        synchronized (lock) {
            if (closed || visible != state || screen != Screen.HISTORY || historyMessageId == null
                    || replyOrigin != null || request != null || write != null || row == null
                    || row.event() || !historyThreadId.equals(row.threadId) || !history.rows.contains(row)) return null;
            NativeInboxCompose.Store store = reader.compose(path, account, historyThreadId, mainExecutor);
            if (store == null) return null;
            Reply target = Reply.from(row);
            return () -> change(() -> {
                if (state != visible) return Change.IGNORE;
                Change result = openLocked(historyThreadId, null, returnToSearch);
                editor = new NativeInboxEditor(store, target);
                return result;
            });
        }
    }

    private Change openLocked(String threadId, String messageId, boolean fromSearch) {
        if (threadId == null) return Change.IGNORE;
        if (!threadId.equals(historyThreadId)) firstUnread = null;
        if (!threadId.equals(historyThreadId) || !Objects.equals(messageId, historyMessageId)) {
            retireEditorLocked();
            position = null;
            historyThreadId = threadId;
            historyMessageId = messageId;
            history = Pane.EMPTY;
        } else if (screen == Screen.HISTORY) {
            return Change.IGNORE;
        } else if (messageId != null) {
            history = history.at(history.newerCount, 0);
        }
        returnToSearch = fromSearch;
        return navigateLocked(Screen.HISTORY);
    }

    void back() {
        change(() -> {
            if (screen == Screen.THREADS) {
                if (list == ThreadList.CHATS) return Change.IGNORE;
                cancelLocked();
                threads = chats;
                chats = Pane.EMPTY;
                list = ThreadList.CHATS;
                return navigateLocked(Screen.THREADS);
            }
            if (replyOrigin != null) {
                restoreReplyLocked();
                return navigateLocked(Screen.HISTORY);
            }
            if (screen == Screen.SEARCH && origin != null) {
                restoreOriginLocked();
                return navigateLocked(Screen.HISTORY);
            }
            return navigateLocked(screen == Screen.HISTORY && returnToSearch
                    ? Screen.SEARCH : Screen.THREADS);
        });
    }

    void showThreads() {
        change(() -> screen == Screen.THREADS ? Change.IGNORE : navigateLocked(Screen.THREADS));
    }

    private Change navigateLocked(Screen next) {
        cancelLocked();
        restoreVisibleMatch = false;
        if (next != Screen.HISTORY && replyOrigin != null) restoreReplyLocked();
        if (next == Screen.THREADS && origin != null) restoreOriginLocked();
        screen = next;
        if (next == Screen.THREADS) firstUnread = null;
        if (next != Screen.HISTORY || !Objects.equals(reminder, historyMessageId)) reminder = null;
        if (next != Screen.HISTORY) retireEditorLocked();
        Pane pane = activeLocked();
        if (pane.loaded || pane.error != NativeInbox.Error.NONE
                || (screen == Screen.SEARCH && !submitted)) return Change.RENDER;
        return Change.READ;
    }

    // Returning to a cached pane must keep its high-water mark and current scroll.
    // Show only committed local activity and leave search matches untouched.
    private void retireEditorLocked() {
        if (editor == null) return;
        threads = threads.withPreview(historyThreadId, editor.savedPreview());
        editor = null;
    }

    void loadMoreThreads() { loadMore(Screen.THREADS); }
    void loadMoreHistory() { loadMore(Screen.HISTORY); }

    void loadMore(Screen target) {
        change(() -> screen == target && request == null && activeLocked().nextCursor != null
                && activeLocked().error == NativeInbox.Error.NONE
                ? Change.READ : Change.IGNORE);
    }

    /** The message of the window whose edges are known, and the times of those edges, or 0 for none. */
    private String edged;
    private long edgeFrom, edgeTo;
    /** The later edge that rows were left out at: there is nothing to page on to. */
    private long edgeMet;

    /**
     * Messages are missing before the first and after the second time around the message a window was opened
     * at. Rows beyond are left out until those are there, as they would seem to follow. Returns whether the
     * window has to be read again for that.
     */
    boolean windowEdges(State visible, long from, long to) {
        synchronized (lock) {
            if (closed || visible != state || visible.selectedMessageId == null) return false;
            boolean moved = historyMessageId.equals(edged) && edgeMet > 0 && edgeMet != to;
            if (!historyMessageId.equals(edged)) edgeMet = 0;
            edged = historyMessageId;
            edgeFrom = from;
            edgeTo = to;
            List<NativeInbox.Message> rows = history.rows;
            return moved || !rows.isEmpty() && (to > 0 && rows.get(0).timestampMs > to
                    || from > 0 && rows.get(rows.size() - 1).timestampMs < from);
        }
    }

    /** Whether messages are missing after the last row of the window on show. */
    boolean endsEarly() {
        synchronized (lock) { return edgeTo > 0 && historyMessageId != null && historyMessageId.equals(edged); }
    }

    /** Whether all there is up to that place is on show. */
    boolean atLateEdge() { synchronized (lock) { return endsEarly() && edgeMet == edgeTo; } }

    /** The page without what lies beyond the edges of its window. The next refresh reads on from there. */
    private NativeInbox.Page withinEdges(NativeInbox.Page page, boolean newer, String cursor) {
        if (screen != Screen.HISTORY || historyMessageId == null || !historyMessageId.equals(edged)
                || edgeFrom <= 0 && edgeTo <= 0) return page;
        List<NativeInbox.Message> rows = new ArrayList<>();
        boolean early = false, late = false;
        for (NativeInbox.Message row : page.messages) {
            if (edgeTo > 0 && row.timestampMs > edgeTo) late = true;
            else if (edgeFrom > 0 && row.timestampMs < edgeFrom) early = true;
            else rows.add(row);
        }
        if (!early && !late) return page;
        if (late) edgeMet = edgeTo;
        return new NativeInbox.Page(rows.toArray(new NativeInbox.Message[0]), early ? null : page.nextCursor,
                late && newer ? cursor : page.newerCursor, 0);
    }

    void loadNewerHistory() {
        change(() -> screen == Screen.HISTORY && historyMessageId != null && request == null
                && history.newerCursor != null && history.error == NativeInbox.Error.NONE && !atLateEdge()
                ? Change.READ_NEWER : Change.IGNORE);
    }

    void retry() {
        change(() -> {
            Pane pane = activeLocked();
            if (request != null || pane.error == NativeInbox.Error.NONE) return Change.IGNORE;
            if (pane.retryRefresh) return Change.REFRESH;
            return pane.retryNewer ? Change.READ_NEWER : Change.READ;
        });
    }

    /** Read a new snapshot without clearing the visible one. Automatic refresh is conditional
     * on the reader still being at the top when the replacement reaches the UI thread. */
    void refreshUpdates(State visible, BooleanSupplier stillAtTop) {
        change(() -> visible == state && state.updatesAvailable && request == null
                ? Change.REFRESH : Change.IGNORE, stillAtTop);
    }

    /** Read the visible list again down to {@code depth} rows, for a view that follows its rows by ID. */
    void refreshInPlace(State visible, int depth) {
        change(() -> visible == state && request == null && activeLocked().loaded
                && activeLocked().error == NativeInbox.Error.NONE
                && (screen != Screen.HISTORY || historyMessageId == null || reader.readOnly())
                ? Change.REFRESH : Change.IGNORE, null, false, depth);
    }

    void refreshThreads() { refresh(Screen.THREADS); }
    void refreshHistory() { refresh(Screen.HISTORY); }

    private void refresh(Screen target) {
        change(() -> {
            if (target == Screen.HISTORY && replyOrigin == null) position = null;
            setPaneLocked(target, Pane.EMPTY);
            if (screen != target) return Change.RENDER;
            cancelLocked();
            return Change.READ;
        });
    }

    void setViewportAnchor(Screen target, int firstVisible, int topOffsetPx) {
        change(() -> {
            if (target != screen || firstVisible < 0) return Change.IGNORE;
            Pane current = activeLocked();
            Pane next = current.at(firstVisible, topOffsetPx);
            if (current == next) return Change.IGNORE;
            setPaneLocked(target, next);
            return Change.RENDER;
        });
    }

    SavedState saveState() {
        return saveState(false);
    }

    SavedState saveState(boolean matchWasVisible) {
        synchronized (lock) {
            return closed ? null : new SavedState(this, screen == Screen.HISTORY && historyMessageId != null
                    && history.loaded && (matchWasVisible || restoreVisibleMatch));
        }
    }

    boolean takeVisibleMatch(State visible) {
        synchronized (lock) {
            if (closed || visible != state || !restoreVisibleMatch) return false;
            restoreVisibleMatch = false;
            return screen == Screen.HISTORY && historyMessageId != null && history.loaded;
        }
    }

    /** Resume interrupted initial reads. A partially read continuation stays available on demand. */
    boolean restoreState(SavedState saved) {
        return change(() -> {
            if (saved == null || saved.changes != changes || !Objects.equals(path, saved.path)
                    || !Objects.equals(account, saved.account)) return Change.IGNORE;
            State previous = saved.snapshot;
            query = previous.query;
            messageQuery = previous.messageQuery;
            submitted = previous.submitted;
            returnToSearch = previous.returnToSearch;
            historyThreadId = saved.historyThreadId;
            historyMessageId = saved.historyMessageId;
            reminder = saved.reminder;
            firstUnread = previous.firstUnread;
            threads = previous.threads;
            results = saved.results;
            server = saved.server;
            history = previous.history;
            list = previous.list;
            menuTab = saved.menuTab;
            chats = saved.chats;
            editor = saved.editor;
            position = saved.position;
            origin = saved.origin;
            replyOrigin = saved.replyOrigin;
            detachActivityLocked();
            activityVersion = previous.activityVersion;
            activityStatus = previous.activityStatus;
            write = saved.write;
            if (write != null) {
                if (write.result() != null) applyActivityLocked(write);
                else write.observe(onActivity);
            }
            Change resume = navigateLocked(previous.screen);
            restoreVisibleMatch = saved.matchWasVisible;
            return resume;
        });
    }

    private Pane activeLocked() {
        return screen == Screen.THREADS ? threads : screen == Screen.SEARCH ? results : history;
    }

    private void setPaneLocked(Screen target, Pane value) {
        switch (target) {
            case THREADS: threads = value; break;
            case SEARCH: results = value; break;
            case HISTORY: history = value; break;
        }
    }

    /** Commit navigation, the exact read arguments and the new snapshot together. */
    private boolean change(Supplier<Change> transition) {
        return change(transition, null, false, 0);
    }

    private boolean change(Supplier<Change> transition, BooleanSupplier stillAtTop) {
        return change(transition, stillAtTop, false, 0);
    }

    private boolean change(Supplier<Change> transition, BooleanSupplier stillAtTop, boolean renderNow, int depth) {
        Request pending = null;
        boolean filter = false;
        State changed;
        synchronized (lock) {
            if (closed) return false;
            Change result = transition.get();
            if (result == Change.IGNORE) return false;
            if (result != Change.RENDER) {
                filter = result == Change.FILTER;
                Pane pane = activeLocked().withError(NativeInbox.Error.NONE, false, false);
                setPaneLocked(screen, pane);
                Pane source = result == Change.REFRESH ? Pane.EMPTY : pane;
                boolean newer = result == Change.READ_NEWER;
                boolean window = result == Change.REFRESH && screen == Screen.HISTORY
                        && historyMessageId != null && reader.readOnly();
                // A window is read again whole, so that it keeps every row the reader can see.
                if (window) depth = Math.max(depth, pane.rows.size());
                long back = result == Change.REFRESH && screen == Screen.HISTORY && depth > 0 && reader.readOnly()
                        && !pane.rows.isEmpty() ? pane.rows.get(pane.rows.size() - 1).timestampMs : 0;
                pending = request = new Request(window ? windowLocked(depth) : readLocked(newer, depth),
                        newer ? source.newerCursor
                        : source.nextCursor, result, changes.revision(), stillAtTop, depth, back);
            }
            state = changed = new State(this);
        }
        if (renderNow) deliver(changed); else emit(changed);
        if (pending != null) execute(pending, filter);
        return true;
    }

    private Function<String, Future<NativeInbox.Page>> readLocked(boolean newer, int depth) {
        String file = path, owner = account, thread = historyThreadId;
        String anchor = historyMessageId, search = messageQuery;
        // Fewer, larger pages when many rows are read again.
        int size = Math.max(pageSize, Math.min(DEEP_PAGE_SIZE, depth));
        switch (screen) {
            case THREADS:
                ThreadList shown = list;
                if (shown != ThreadList.CHATS)
                    return cursor -> reader.readList(file, owner, shown, cursor, size);
                String filter = query;
                if (reader.searchesChats() && hasQueryText(filter))
                    return cursor -> reader.searchChats(file, owner, filter, cursor, size);
                return cursor -> reader.readThreads(file, owner, cursor, size);
            case SEARCH:
                if (origin == null) return cursor -> reader.searchMessages(file, owner, search, cursor, size);
                String scope = origin.thread;
                return cursor -> reader.searchThread(file, owner, scope, search, cursor, size);
            case HISTORY:
                if (newer) return cursor -> reader.readNewerHistory(file, owner, thread, cursor, size);
                return cursor -> anchor != null && cursor == null
                        ? reader.readFromMessage(file, owner, thread, anchor, size)
                        : reader.readHistory(file, owner, thread, cursor, size);
            default: throw new AssertionError(screen);
        }
    }

    /**
     * Reads a signed-in window again from its newest loaded row, so that it holds the rows as they
     * are now and a later message is a newer page. The message the window was opened on is looked up
     * too: once it is gone the read fails, as any read of the window would. A newest row that was
     * removed gives way to the next one.
     */
    private Function<String, Future<NativeInbox.Page>> windowLocked(int depth) {
        String file = path, owner = account, thread = historyThreadId;
        String target = historyMessageId.equals(released) ? null : historyMessageId;
        List<NativeInbox.Message> shown = history.rows;
        int size = Math.max(pageSize, Math.min(DEEP_PAGE_SIZE, depth));
        return cursor -> {
            if (cursor != null) return reader.readHistory(file, owner, thread, cursor, size);
            FutureTask<NativeInbox.Page> read = new FutureTask<>(() -> {
                if (target != null) {
                    NativeInbox.Page found = reader.readFromMessage(file, owner, thread, target, 1).get();
                    if (!found.isSuccess()) return found;
                }
                NativeInbox.Page page = NativeInbox.Page.failure(NativeInbox.Error.READ_FAILED);
                for (int i = 0; i < Math.min(shown.size(), WINDOW_ANCHORS) && !page.isSuccess(); i++) {
                    page = reader.readFromMessage(file, owner, thread, shown.get(i).id, size).get();
                }
                return page;
            });
            read.run();
            return read;
        };
    }

    private void execute(Request pending, boolean filter) {
        FutureTask<Void> task = new FutureTask<>(() -> {
            synchronized (lock) {
                if (pending != request) return null;
            }
            List<NativeInbox.Page> pages = new ArrayList<>();
            NativeInbox.Page page = null;
            try {
                String cursor = pending.cursor;
                int read = 0;
                do {
                    page = null;
                    Future<NativeInbox.Page> future = pending.read.apply(cursor);
                    if (future == null) break;
                    synchronized (lock) {
                        if (pending != request) {
                            future.cancel(true);
                            return null;
                        }
                        pending.pageFuture = future;
                    }
                    page = future.get();
                    if (page == null || !page.isSuccess()) break;
                    pages.add(page);
                    read += page.messages.size();
                    cursor = page.nextCursor;
                } while (cursor != null && !page.messages.isEmpty()
                        && (read < pending.depth || read < pending.depth + MOST_BETWEEN
                                && page.messages.get(page.messages.size() - 1).timestampMs > pending.back
                                && pending.back > 0));
            } catch (InterruptedException ignored) {
                page = null;
                Thread.currentThread().interrupt();
            } catch (Throwable ignored) {
                page = null;
                // Keep storage exceptions and local identifiers out of the UI and logs.
            }
            // Rows without the rest of their list would move the reader, so all pages count or none.
            if (page == null) page = NativeInbox.Page.failure(NativeInbox.Error.READ_FAILED);
            finishLater(pending, page.isSuccess() ? pages : Collections.singletonList(page));
            return null;
        });
        synchronized (lock) {
            if (pending != request) return;
            pending.waiter = task;
        }
        try {
            // Retire stale rows immediately but coalesce bursts of typed queries.
            // Clearing the field, paging and navigation never wait for this timer.
            if (filter && worker instanceof ScheduledThreadPoolExecutor) {
                Future<?> delay = ((ScheduledThreadPoolExecutor)worker).schedule(task, 120, TimeUnit.MILLISECONDS);
                synchronized (lock) {
                    if (pending == request) pending.delayed = delay;
                    else delay.cancel(false);
                }
            } else worker.execute(task);
        } catch (RejectedExecutionException ignored) {
            finishLater(pending, Collections.singletonList(NativeInbox.Page.failure(NativeInbox.Error.BUSY)));
        }
    }

    private void finishLater(Request pending, List<NativeInbox.Page> pages) {
        NativeInbox.Page page = pages.get(0);
        try {
            mainExecutor.execute(() -> change(() -> {
                if (pending != request) return Change.IGNORE;
                request = null;
                if (pending.stillAtTop != null && !pending.stillAtTop.getAsBoolean()) return Change.RENDER;
                Pane source = pending.refresh ? Pane.EMPTY : activeLocked();
                if (screen == Screen.HISTORY && pending.refresh && page.isSuccess() && replyOrigin == null) {
                    position = null;
                }
                if (replyOrigin != null && page.isSuccess()) {
                    boolean invalid = !source.loaded && !pending.refresh && (page.messages.isEmpty()
                            || !historyMessageId.equals(page.messages.get(0).id));
                    for (NativeInbox.Message row : page.messages) {
                        if (!historyThreadId.equals(row.threadId)) invalid = true;
                    }
                    if (invalid) {
                        history = history.withError(NativeInbox.Error.READ_FAILED, pending.newer, pending.refresh);
                        return Change.RENDER;
                    }
                }
                if (screen == Screen.SEARCH && origin != null && page.isSuccess()) {
                    for (NativeInbox.Message row : page.messages) {
                        if (!origin.thread.equals(row.threadId)) {
                            results = results.withError(NativeInbox.Error.READ_FAILED, false, pending.refresh);
                            return Change.RENDER;
                        }
                    }
                }
                String filter = screen == Screen.THREADS && list == ThreadList.CHATS
                        && !reader.searchesChats() ? query : "";
                Pane result = source;
                if (page.isSuccess()) {
                    for (NativeInbox.Page each : pages) {
                        result = result.merge(withinEdges(each, pending.newer, pending.cursor), filter,
                                pending.newer, pending.generation);
                    }
                    if (screen == Screen.HISTORY && !source.loaded && !pending.refresh && firstUnread != null
                            && historyMessageId == null) {
                        int first = result.indexOf(firstUnread);
                        if (first >= 0) {
                            position = new HistoryPosition(null, first, 0);
                        } else if (result.nextCursor != null) {
                            // Own messages and group events can put even a small unread count off the first page.
                            historyMessageId = firstUnread;
                            history = Pane.EMPTY;
                            return Change.READ;
                        } else firstUnread = null;
                    }
                    if (pending.refresh && screen == Screen.HISTORY && historyMessageId != null) {
                        result = result.anchoredAt(Math.max(0, result.indexOf(historyMessageId)));
                    }
                } else if (screen == Screen.HISTORY && historyMessageId != null
                        && (historyMessageId.equals(firstUnread) || historyMessageId.equals(reminder))
                        && !pending.newer && pending.cursor == null && page.error == NativeInbox.Error.READ_FAILED) {
                    // A deleted or expired entry must not strand the reader in a missing window.
                    historyMessageId = firstUnread = reminder = null;
                    position = null;
                    history = Pane.EMPTY;
                    return Change.READ;
                } else result = activeLocked().withError(page.error, pending.newer, pending.refresh);
                setPaneLocked(screen, result);
                return Change.RENDER;
            }, null, pending.stillAtTop != null, 0));
        } catch (RejectedExecutionException ignored) {
            // The owning lifecycle may already have stopped its UI executor.
        }
    }

    // For automatic replacements, check the viewport and submit the replacement in one
    // main-loop callback. Posting again would let a scroll slip between those two actions.
    private void deliver(State snapshot) {
        Listener target;
        synchronized (lock) {
            if (closed || state != snapshot) return;
            target = listener;
        }
        if (target != null) target.onState(snapshot);
    }

    private void emit(State snapshot) {
        try {
            mainExecutor.execute(() -> deliver(snapshot));
        } catch (RejectedExecutionException ignored) {
            // The owning lifecycle may already have stopped its UI executor.
        }
    }

    private void cancelLocked() {
        Request retired = request;
        request = null;
        if (retired == null) return;
        if (retired.delayed != null) retired.delayed.cancel(false);
        if (retired.waiter != null) retired.waiter.cancel(true);
        if (retired.pageFuture != null) retired.pageFuture.cancel(true);
    }

    @Override public void close() {
        synchronized (lock) {
            if (closed) return;
            closed = true;
            changes.remove(onInsert);
            cancelLocked();
            detachActivityLocked();
            listener = null;
            editor = null;
            replyOrigin = null;
            origin = null;
            forgetServerLocked();
            state = new State(this);
        }
        // Activity teardown runs on the UI thread. Late callbacks are already invalid.
        if (ownedWorker != null) ownedWorker.shutdownNow();
    }
}
