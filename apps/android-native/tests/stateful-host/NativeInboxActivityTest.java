package org.messengpui.nativeapp;

import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.Arrays;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;

import org.messengpui.nativeapp.NativeInbox.Activity;
import org.messengpui.nativeapp.NativeInbox.Message;
import org.messengpui.nativeapp.NativeInbox.Page;
import org.messengpui.nativeapp.NativeInboxActivity.Result;
import org.messengpui.nativeapp.NativeInboxActivity.Store;
import static org.messengpui.nativeapp.NativeInboxActivity.*;

/** Real JNI over synthetic databases. Every reopen runs in a new VM. */
public final class NativeInboxActivityTest {
    private static final String THREAD = "messengpui-inbox-v1:account:7:other:7:8";
    private static int assertions;

    private static void check(boolean ok, String reason) {
        assertions++;
        if (!ok) throw new AssertionError(reason);
    }

    private static Page page(Future<Page> result) throws Exception {
        Page page = result.get(10, TimeUnit.SECONDS);
        check(page.isSuccess() && !page.messages.isEmpty(), "received page accessible");
        return page;
    }

    private static Message head(String path) throws Exception {
        Message found = null;
        for (Message item : page(NativeInbox.readThreads(path, "7", null, 50)).messages) {
            if (item.threadId.equals(THREAD)) found = item;
            else check(item.activity == Activity.EMPTY, "isolate other thread");
        }
        check(found != null && found.preview != null && found.preview.pendingCount == 49,
                "activity keeps companion previews");
        return found;
    }

    private static Result change(Store store, Message row, int choice, int status) throws Exception {
        CompletableFuture<Result> future = new CompletableFuture<>();
        store.apply(row, choice, result -> {
            if (NativeInbox.DATABASE.isHeldByCurrentThread()) {
                future.completeExceptionally(new AssertionError("callback under lock"));
            } else future.complete(result);
        });
        Result result = future.get(10, TimeUnit.SECONDS);
        check(result.status == status, "expected status " + status + " got " + result.status);
        check((result.current != null) == (status == OK || status == CONFLICT), "empty on refusal");
        return result;
    }

    private static void write(String path, Path activity) throws Exception {
        Store store = bind(path, "7", Runnable::run);
        Message initial = head(path);
        Message older = page(NativeInbox.readHistory(path, "7", THREAD, null, 2)).messages.get(1);
        check(initial.activity == Activity.EMPTY && older.activity == Activity.EMPTY, "no local choices");
        change(bind(path, "8", Runnable::run), initial, 1, FAILED);
        change(store, older, MARK_READ, STALE);
        change(store, new Message(initial.id, THREAD + " ", "8", "", 0), 1, INVALID);
        change(store, new Message("\ud800", THREAD, "8", "", 0), 1, INVALID);
        change(store, new Message(initial.id, THREAD, "8", "", 0, null,
                new Activity(-1, 0, -1, Activity.UNKNOWN)), 1, INVALID);
        for (int code : new int[]{-1, 9, 257, Integer.MAX_VALUE}) change(store, initial, code, INVALID);
        change(store, initial, 0, OK);
        check(!Files.exists(activity), "no file on no-op or invalid change");
        Result read = change(store, initial, MARK_READ, OK);
        check(read.current.read == Activity.READ && read.current.readRevision == 1, "mark read");
        check(change(store, initial, MARK_READ, OK).current.readRevision == 1, "absolute retry");
        check(change(store, initial, MARK_UNREAD, CONFLICT).current.read == Activity.READ, "stale marker");
        check(change(store, initial, 3, OK).current.reaction == 3, "independent reaction revision");
        Message current = head(path);
        check(current.activity.read == Activity.READ && current.activity.reaction == 3,
                "both choices on one head");
        change(store, current, MARK_UNREAD, OK);
        change(store, current, 0, OK);
        Result stale = change(store, initial, 3, CONFLICT);
        check(stale.current.reaction == 0 && stale.current.reactionRevision == 2,
                "stale add never resurrects a removed reaction");
        change(store, older, 6, OK);
        Path journal = Paths.get(activity + "-journal");
        Files.write(journal, new byte[]{3, 7});
        check(head(path).activity == Activity.EMPTY, "activity refusal leaves received rows accessible");
        change(store, current, 4, FAILED);
        check(Arrays.equals(Files.readAllBytes(journal), new byte[]{3, 7}), "journal untouched");
        Files.delete(journal);
    }

    public static void main(String[] args) throws Exception {
        String path = args[0];
        Path db = Paths.get(path), drafts = Paths.get(path + ".compose");
        byte[] received = Files.readAllBytes(db), local = Files.readAllBytes(drafts);
        if (args[1].equals("write")) write(path, Paths.get(path + ".activity"));
        Message head = head(path);
        check(head.activity.read == Activity.UNREAD && head.activity.readRevision == 2
                && head.activity.reaction == 0 && head.activity.reactionRevision == 2, "durable head");
        Page first = page(NativeInbox.readHistory(path, "7", THREAD, null, 1));
        check(first.messages.get(0).activity.read == Activity.UNREAD, "marker on latest head");
        Message older = page(NativeInbox.readHistory(path, "7", THREAD, first.nextCursor, 1)).messages.get(0);
        check(older.activity.reaction == 6 && older.activity.read == Activity.UNKNOWN, "older reaction");
        Page match = page(NativeInbox.readFromMessage(path, "7", THREAD, older.id, 1));
        check(match.messages.get(0).activity.reaction == 6, "exact hit");
        Message newer = page(NativeInbox.readNewerHistory(path, "7", THREAD, match.newerCursor, 1)).messages.get(0);
        check(newer.id.equals(head.id) && newer.activity.reactionRevision == 2
                && newer.activity.read == Activity.UNKNOWN, "newer context is not a thread marker");
        Page results = page(NativeInbox.searchMessages(path, "7", "body", null, 50));
        boolean found = false;
        for (Message row : results.messages) if (older.id.equals(row.id)) found = row.activity.reaction == 6;
        check(found, "reaction on exact search result");
        check(Arrays.equals(received, Files.readAllBytes(db)) && Arrays.equals(local, Files.readAllBytes(drafts)),
                "no change to received or draft bytes");
        System.out.println("NativeInboxActivityTest " + db.getFileName() + " " + args[1] + " "
                + assertions + " assertions passed");
    }
}
