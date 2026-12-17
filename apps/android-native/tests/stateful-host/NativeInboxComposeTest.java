package org.messengpui.nativeapp;

import java.lang.reflect.Method;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.Arrays;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

import org.messengpui.nativeapp.NativeInboxCompose.Command;
import org.messengpui.nativeapp.NativeInboxCompose.Error;
import org.messengpui.nativeapp.NativeInboxCompose.Pending;
import org.messengpui.nativeapp.NativeInboxCompose.Snapshot;
import org.messengpui.nativeapp.NativeInboxCompose.Store;

/** Real SQLite in two modes, with a fresh JVM for every reopen. */
public final class NativeInboxComposeTest {
    private static final String THREAD = "messengpui-inbox-v1:account:7:other:7:8";
    private static final String BODY = "  नमस्ते \n\u0000雪🧺e\u0301  ";
    private static int assertions;

    private static void check(boolean condition, String reason) {
        assertions++;
        if (!condition) throw new AssertionError(reason);
    }

    private static Snapshot request(Store store, Command command, Error expected) throws Exception {
        CompletableFuture<Snapshot> result = new CompletableFuture<>();
        store.apply(command, reply -> {
            if (NativeInbox.DATABASE.isHeldByCurrentThread()) {
                result.completeExceptionally(new AssertionError("callback while holding database lock"));
            } else result.complete(reply);
        });
        Snapshot value = result.get(10, TimeUnit.SECONDS);
        check(value.error == expected, "expected " + expected + " but got " + value.error);
        if (expected != Error.NONE) {
            check(value.draft.isEmpty() && value.revision == 0 && value.pending.isEmpty()
                    && value.reply == null, "empty failure");
        }
        return value;
    }

    private static String repeat(String value, int count) {
        StringBuilder result = new StringBuilder();
        for (int i = 0; i < count; i++) result.append(value);
        return result.toString();
    }

    private static NativeInbox.Message head(Path db) throws Exception {
        NativeInbox.Page page = NativeInbox.readThreads(db.toString(), "7", null, 50).get(10, TimeUnit.SECONDS);
        check(page.isSuccess(), "received page still available");
        NativeInbox.Message selected = null;
        for (NativeInbox.Message message : page.messages) {
            if (THREAD.equals(message.threadId)) {
                check(selected == null, "exactly one matching head");
                selected = message;
            } else check(message.preview == null, "other conversations have no local activity");
        }
        check(selected != null, "received thread still available");
        return selected;
    }

    private static void checkPreview(Path db, long revision, boolean draft, int count, String excerpt)
            throws Exception {
        NativeInbox.Message row = head(db);
        NativeInbox.Preview preview = row.preview;
        check(preview != null && preview.revision == revision && preview.draft == draft
                && preview.pendingCount == count && excerpt.equals(preview.excerpt), "local excerpt and count");
        NativeInbox.Message received = NativeInbox.readHistory(db.toString(), "7", THREAD, null, 1)
                .get(10, TimeUnit.SECONDS).messages.get(0);
        check(received.preview == null && received.body.equals(row.body) && received.id.equals(row.id)
                && received.timestampMs == row.timestampMs, "received body and order unchanged");
    }

    private static void write(Path db, Store store, Path compose) throws Exception {
        Snapshot initial = request(store, Command.load(), Error.NONE);
        check(head(db).preview == null && !Files.exists(compose), "no preview before first save");
        check(initial.revision == 0 && initial.draft.isEmpty() && initial.pending.isEmpty(), "empty");
        request(NativeInboxCompose.bind(db.toString(), "8", THREAD, Runnable::run),
                Command.save(0, BODY), Error.STORAGE);
        request(NativeInboxCompose.bind(db.toString(), "7", THREAD + " ", Runnable::run),
                Command.save(0, BODY), Error.INVALID);
        request(NativeInboxCompose.bind(db + "\u0000", "7", THREAD, Runnable::run),
                Command.load(), Error.INVALID);
        request(NativeInboxCompose.bind(db.toString(), "7", "\ud800", Runnable::run),
                Command.load(), Error.INVALID);
        request(NativeInboxCompose.bind(db.toString(), repeat("雪", 171), THREAD, Runnable::run),
                Command.load(), Error.INVALID);
        request(store, Command.save(1, "stale"), Error.CONFLICT);
        request(store, Command.save(-1, BODY), Error.INVALID);
        for (String text : new String[]{null, "a\ud800", "\udc00x", repeat("a", 20001),
                repeat("🧺", 16385), repeat("a", 40001)}) {
            request(store, Command.save(0, text), Error.INVALID);
            request(store, Command.queue(0, "x", text, 0), Error.INVALID);
        }
        for (String id : new String[]{null, "", "x\n", "\ud800", repeat("ç", 65)}) {
            request(store, Command.queue(0, id, BODY, 1), Error.INVALID);
            request(store, Command.remove(0, id), Error.INVALID);
        }
        request(store, Command.queue(0, "x", BODY, -1), Error.INVALID);
        request(store, Command.queue(0, "x", "\t\u2002\u0085", 0), Error.INVALID);
        Method raw = NativeInboxCompose.class.getDeclaredMethod("applyNative", String.class,
                String.class, String.class, int.class, long.class, String.class, String.class, long.class, String.class);
        raw.setAccessible(true);
        for (int opcode : new int[]{-1, 0, 1, 3, 4}) {
            Snapshot invalid = (Snapshot) raw.invoke(null, db.toString(), "7", THREAD, opcode, 0L,
                    "wrong shape", "body", 3L, null);
            check(invalid.error == Error.INVALID, "malformed opcode " + opcode);
        }
        for (String id : new String[]{"", "\ud800", "x\n", repeat("火", 171), "missing"}) {
            request(store, Command.save(0, BODY, id), Error.INVALID);
            request(store, Command.queue(0, "a", BODY, 1, id), Error.INVALID);
        }
        check(!Files.exists(compose), "no side effects on read or refusal");
        String large = repeat("🐠", 16384);
        check(large.equals(request(store, Command.save(0, large), Error.NONE).draft), "64 KiB");
        checkPreview(db, 1, true, 0, repeat("🐠", 160) + "…");
        Snapshot saved = request(store, Command.save(1, BODY), Error.NONE);
        check(saved.revision == 2 && saved.draft.equals(BODY), "draft exact");
        Command queue = Command.queue(2, "local-🧵", BODY, Long.MAX_VALUE);
        Snapshot queued = request(store, queue, Error.NONE);
        check(queued.revision == 3 && queued.draft.isEmpty() && queued.pending.size() == 1, "atomic queue");
        checkPreview(db, 3, false, 1, BODY);
        Pending first = queued.pending.get(0);
        check(first.clientId.equals("local-🧵") && first.body.equals(BODY)
                && first.timestampMs == Long.MAX_VALUE, "pending exact");
        try {
            queued.pending.clear();
            throw new AssertionError("mutable pending");
        } catch (UnsupportedOperationException expected) { assertions++; }
        Snapshot after = request(store, Command.save(3, "after"), Error.NONE);
        check(after.pending == queued.pending && after.pending.get(0) == first,
                "checked save reuses pending entries instead of rebuilding bodies");
        Snapshot identical = request(store, Command.save(4, "after"), Error.NONE);
        check(identical.revision == 4 && identical.pending == after.pending, "no-op save");
        Store fresh = NativeInboxCompose.bind(db.toString(), "7", THREAD, Runnable::run);
        Snapshot noCache = request(fresh, Command.save(4, "after"), Error.NONE);
        check(noCache.pending.size() == 1 && noCache.pending.get(0).body.equals(BODY),
                "first operation may be a save without loading");
        Snapshot replay = request(store, queue, Error.NONE);
        check(replay.revision == 4 && replay.draft.equals("after") && replay.pending.size() == 1,
                "replaying cannot lose next draft");
        request(store, Command.queue(4, "local-🧵", "other", Long.MAX_VALUE), Error.CONFLICT);
        request(store, Command.remove(3, first.clientId), Error.CONFLICT);
        for (int i = 1; i < NativeInboxCompose.LIMIT; i++) {
            Snapshot next = request(store, Command.queue(3+i, "key"+i, "Body "+i, 100-i), Error.NONE);
            check(next.pending.size() == i+1 && next.pending.get(i).body.equals("Body "+i), "queue order");
        }
        request(store, Command.queue(53, "overflow", "Oops", 0), Error.FULL);
        checkPreview(db, 53, false, 50, "Body 49");
        NativeInbox.Page search = NativeInbox.searchMessages(db.toString(), "7", "Body 49", null, 10)
                .get(10, TimeUnit.SECONDS);
        check(search.isSuccess() && search.messages.isEmpty(), "no pending text in received search");
        request(fresh, Command.save(4, "would lose a queue"), Error.CONFLICT);
        Snapshot full = request(fresh, Command.save(53, BODY), Error.NONE);
        check(full.pending.size() == 50 && full.pending.get(49).body.equals("Body 49"),
                "a new revision gets current queue from disk");
        request(fresh, Command.save(54, "\ud800"), Error.INVALID);
        check(request(fresh, Command.load(), Error.NONE).draft.equals(BODY), "invalid draft unchanged");
        Snapshot removed = request(store, Command.remove(54, first.clientId), Error.NONE);
        check(removed.revision == 55 && removed.pending.size() == 49 && removed.draft.equals(BODY),
                "selected removal");
        request(store, queue, Error.CONFLICT);
        check(request(store, Command.load(), Error.NONE).revision == 55,
                "restore the pending list before a blocked draft save");
        Path recovery = Paths.get(compose + "-journal");
        Files.write(recovery, new byte[]{4, 2});
        check(head(db).preview == null, "blocked companion does not block the received page");
        request(store, Command.save(55, "blocked"), Error.STORAGE);
        request(store, Command.load(), Error.STORAGE);
        check(Arrays.equals(Files.readAllBytes(recovery), new byte[]{4, 2}), "journal retained");
        Files.delete(recovery);
        check(NativeInbox.readHistory(db.toString(), "7", THREAD, null, 100)
                .get(10, TimeUnit.SECONDS).messages.size() == 2, "received history is separate");
    }

    private static void writeReplies(Path db, Store store) throws Exception {
        NativeInbox.Message source = head(db);
        Snapshot quote = request(store, Command.save(55, "", source.id), Error.NONE);
        check(quote.reply.id.equals(source.id) && quote.reply.sender.equals(source.senderId)
                && quote.reply.excerpt.equals(NativeInboxCompose.Reply.from(source).excerpt), "verified source");
        check(quote.preview().draft && quote.preview().excerpt.isEmpty(), "quote-only draft");
        checkPreview(db, 56, true, 49, "");
        Command answer = Command.queue(56, "answer", "reply!", 200, source.id);
        Snapshot answered = request(store, answer, Error.NONE);
        check(answered.reply == null && answered.draft.isEmpty() && answered.pending.size() == 50
                && answered.pending.get(49).reply.id.equals(source.id), "reply moved to queue");
        Snapshot next = request(store, Command.save(57, BODY, source.id), Error.NONE);
        check(next.pending == answered.pending && next.reply.id.equals(source.id), "reuse with quoted save");
        request(store, Command.queue(56, "answer", "reply!", 200), Error.CONFLICT);
        Snapshot retry = request(store, answer, Error.NONE);
        check(retry.revision == 58 && retry.reply.id.equals(source.id) && retry.draft.equals(BODY),
                "exact replay preserves newer quoted draft");
    }

    private static void capacity(Store store) throws Exception {
        CountDownLatch entered = new CountDownLatch(1), release = new CountDownLatch(1);
        AtomicInteger callbacks = new AtomicInteger();
        NativeInbox.execute(() -> {
            entered.countDown();
            try { release.await(10, TimeUnit.SECONDS); }
            catch (InterruptedException interrupted) { Thread.currentThread().interrupt(); }
        });
        check(entered.await(10, TimeUnit.SECONDS), "worker running");
        try {
            for (int i = 0; i < 16; i++) NativeInbox.execute(callbacks::incrementAndGet);
            request(store, Command.save(55, "rejected"), Error.BUSY);
        } finally { release.countDown(); }
        for (int i = 0; callbacks.get() != 16 && i < 1000; i++) Thread.sleep(1);
        check(callbacks.get() == 16, "all accepted callbacks ran");
    }

    public static void main(String[] args) throws Exception {
        Path db = Paths.get(args[0]), compose = Paths.get(args[0] + ".compose");
        byte[] input = Files.readAllBytes(db);
        Store store = NativeInboxCompose.bind(db.toString(), "7", THREAD, Runnable::run);
        if (args[1].equals("write")) write(db, store, compose);
        else capacity(store);
        Snapshot legacy = request(store, Command.load(), Error.NONE);
        checkPreview(db, 55, true, 49, BODY);
        check(legacy.draft.equals(BODY) && legacy.revision == 55
                && legacy.pending.size() == 49 && legacy.pending.get(0).clientId.equals("key1")
                && legacy.pending.get(48).timestampMs == 51, "persistent order and draft");
        // Upgrade a separate copy so the existing activity checks still cover v1.
        Path quoted = Paths.get(args[0] + ".quoted");
        Store replies = NativeInboxCompose.bind(quoted.toString(), "7", THREAD, Runnable::run);
        if (args[1].equals("write")) {
            Files.copy(db, quoted);
            Files.copy(compose, Paths.get(quoted + ".compose"));
            writeReplies(quoted, replies);
        }
        Snapshot reopened = request(replies, Command.load(), Error.NONE);
        checkPreview(quoted, 58, true, 50, BODY);
        check(reopened.draft.equals(BODY) && reopened.revision == 58
                && reopened.pending.size() == 50 && reopened.pending.get(0).clientId.equals("key1")
                && reopened.pending.get(48).timestampMs == 51, "persistent order and draft");
        NativeInbox.Message source = head(quoted);
        check(reopened.reply.id.equals(source.id) && reopened.pending.get(49).reply.id.equals(source.id)
                && reopened.pending.get(0).reply == null, "draft and last reply persisted separately");
        if (args[1].equals("reopen")) {
            Snapshot removed = request(replies, Command.remove(58, "answer"), Error.NONE);
            check(removed.pending.size() == 49 && removed.reply.id.equals(source.id), "remove only selected reply");
            check(request(replies, Command.save(59, BODY), Error.NONE).reply == null, "clear draft quote only");
        }
        check(Arrays.equals(input, Files.readAllBytes(quoted)), "quoted inbox bytes unchanged");
        check(Arrays.equals(input, Files.readAllBytes(db)), "inbox bytes unchanged");
        System.out.println("NativeInboxComposeTest " + db.getFileName() + " " + args[1] + " "
                + assertions + " assertions passed");
    }
}
