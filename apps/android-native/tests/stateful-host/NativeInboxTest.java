package org.messengpui.nativeapp;

import java.lang.reflect.Method;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.security.MessageDigest;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;

/** Real Java/JNI regression over the synthetic packet-backed inbox fixture. */
public final class NativeInboxTest {
    private static int assertions;

    private NativeInboxTest() {}

    public static void main(String[] args) throws Exception {
        if (args.length != 1) {
            throw new AssertionError("expected one fixture database path");
        }
        Path database = new java.io.File(args[0]).toPath();
        Path missing = database.resolveSibling("missing-inbox.sqlite");
        String account = "7";
        String thread = "messengpui-inbox-v1:account:7:other:7:8";
        String exactBody = "  hello\n🙂 é  ";

        byte[] before = MessageDigest.getInstance("SHA-256").digest(Files.readAllBytes(database));

        NativeInbox.Page latest = await(NativeInbox.readThreads(database.toString(), account, null, 20));
        check(latest.isSuccess(), "thread head read succeeds");
        check(latest.messages.size() == 1, "only one account thread is exposed");
        check(latest.messages.get(0).threadId.equals(thread), "opaque normalized thread id is exact");
        check(latest.messages.get(0).body.equals(exactBody), "exact Unicode and whitespace survive JNI");
        check(latest.messages.get(0).id.equals("mid.0001:opaque"), "message id is opaque and exact");
        check(latest.messages.get(0).senderId.equals("8"), "sender id is exact");
        check(latest.messages.get(0).timestampMs == 1700000000123L, "timestamp survives JNI");
        check(latest.nextCursor == null && latest.newerCursor == null,
                "single thread has no further head page or newer cursor");

        NativeInbox.Page firstHistory = await(NativeInbox.readHistory(
                database.toString(), account, thread, null, 1));
        check(firstHistory.isSuccess(), "history read succeeds");
        check(firstHistory.messages.size() == 1, "history page obeys requested limit");
        check(firstHistory.nextCursor != null && firstHistory.newerCursor == null,
                "ordinary bounded history only returns an older continuation");
        check(firstHistory.messages.get(0).id.equals("mid.0001:opaque"), "history keeps the newest row first");

        NativeInbox.Page secondHistory = await(NativeInbox.readHistory(
                database.toString(), account, thread, firstHistory.nextCursor, 1));
        check(secondHistory.isSuccess(), "opaque history continuation succeeds");
        check(secondHistory.messages.size() == 1, "continuation returns one row");
        check(secondHistory.messages.get(0).id.equals("mid.peer"), "continuation reaches the older opaque row");
        check(secondHistory.nextCursor == null, "last history page has no continuation");

        searchAndOpen(database.toString(), account, thread, firstHistory.nextCursor, exactBody);

        NativeInbox.Page wrongCursorScope = await(NativeInbox.readThreads(
                database.toString(), account, firstHistory.nextCursor, 1));
        check(wrongCursorScope.error == NativeInbox.Error.READ_FAILED,
                "a conversation cursor cannot be reused for the thread list");
        NativeInbox.Page wrongAccount = await(NativeInbox.readThreads(database.toString(), "8", null, 1));
        check(wrongAccount.error == NativeInbox.Error.READ_FAILED,
                "another account receives only a generic read failure");

        NativeInbox.Page invalidLimit = await(NativeInbox.readThreads(database.toString(), account, null, 0));
        check(invalidLimit.error == NativeInbox.Error.INVALID_REQUEST, "zero page size is rejected");
        NativeInbox.Page oversizedLimit = await(NativeInbox.readHistory(
                database.toString(), account, thread, null, 101));
        check(oversizedLimit.error == NativeInbox.Error.INVALID_REQUEST, "oversized page is rejected");
        NativeInbox.Page oversizedCursor = await(NativeInbox.readThreads(
                database.toString(), account, repeat('c', 4097), 1));
        check(oversizedCursor.error == NativeInbox.Error.INVALID_REQUEST, "oversized cursor is rejected");

        // Cross the JNI boundary directly to avoid the Java facade's length checks.
        Method read = NativeInbox.class.getDeclaredMethod("readThreadsNative",
                String.class, String.class, String.class, int.class);
        read.setAccessible(true);
        checkNativeRejection(read, database.toString(), "\ud800", null, "isolated high surrogate in owner");
        checkNativeRejection(read, database.toString(), account, "\udc00", "isolated low surrogate in cursor");
        checkNativeRejection(read, repeat('p', 4097), account, null, "oversized native path");
        checkNativeRejection(read, database.toString(), repeat('a', 513), null, "oversized native owner");
        checkNativeRejection(read, database.toString(), account, repeat('ç', 2049), "oversized UTF-8 cursor");

        NativeInbox.Page missingPage = await(NativeInbox.readThreads(missing.toString(), account, null, 1));
        check(missingPage.error == NativeInbox.Error.READ_FAILED, "missing file produces a generic failure");
        check(!Files.exists(missing), "missing read-only database is never created");
        failed(await(NativeInbox.searchMessages(missing.toString(), account, "body", null, 2)),
                NativeInbox.Error.READ_FAILED, "search requires an existing database");
        failed(await(NativeInbox.readFromMessage(missing.toString(), account, thread, "mid.peer", 2)),
                NativeInbox.Error.READ_FAILED, "anchored read requires an existing database");
        failed(await(NativeInbox.readNewerHistory(missing.toString(), account, thread, "token", 2)),
                NativeInbox.Error.READ_FAILED, "newer history requires an existing database");
        check(!Files.exists(missing), "search and anchored history leave a missing file absent");
        recheckStorage(database, account, thread);

        byte[] after = MessageDigest.getInstance("SHA-256").digest(Files.readAllBytes(database));
        check(MessageDigest.isEqual(before, after), "read-only JNI calls leave the inbox bytes unchanged");
        System.out.println("NativeInboxTest: " + assertions + " assertions passed");
    }

    private static void recheckStorage(Path database, String account, String thread) throws Exception {
        Path directory = Files.createTempDirectory(database.toAbsolutePath().getParent(), "read-check-");
        Path copy = directory.resolve("inbox.sqlite");
        Path replacement = directory.resolve("replacement");
        Path journal = directory.resolve("inbox.sqlite-journal");
        try {
            Files.copy(database, copy);
            String path = copy.toString();
            check(await(NativeInbox.readThreads(path, account, null, 1)).isSuccess(), "validate copy");
            check(await(NativeInbox.readHistory(path, account, thread, null, 1)).isSuccess(), "reread copy");
            byte[] invalid = Files.readAllBytes(copy);
            java.util.Arrays.fill(invalid, 68, 72, (byte) 0); // SQLite application_id
            Files.write(replacement, invalid);
            Files.setLastModifiedTime(replacement, Files.getLastModifiedTime(copy));
            Files.move(replacement, copy, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
            failed(await(NativeInbox.readThreads(path, account, null, 1)), NativeInbox.Error.READ_FAILED,
                    "reject an equal-size replacement with the same modification time");
            Files.copy(database, copy, StandardCopyOption.REPLACE_EXISTING);
            check(await(NativeInbox.readThreads(path, account, null, 1)).isSuccess(), "retry after restoration");
            byte[] pending = new byte[]{1, 2, 3};
            Files.write(journal, pending);
            failed(await(NativeInbox.searchMessages(path, account, "body", null, 1)), NativeInbox.Error.READ_FAILED,
                    "preserve an existing rollback journal");
            check(java.util.Arrays.equals(pending, Files.readAllBytes(journal)), "journal bytes untouched");
            Files.delete(journal);
            check(await(NativeInbox.readHistory(path, account, thread, null, 1)).isSuccess(), "retry after journal");
            Files.delete(copy);
            failed(await(NativeInbox.readThreads(path, account, null, 1)), NativeInbox.Error.READ_FAILED,
                    "a previously validated file can disappear");
            check(!Files.exists(copy), "the reader does not recreate the file");
        } finally {
            Files.deleteIfExists(replacement);
            Files.deleteIfExists(journal);
            Files.deleteIfExists(copy);
            Files.delete(directory);
        }
    }

    private static void searchAndOpen(String path, String owner, String thread, String historyCursor,
            String exactBody) throws Exception {
        String query = "  \"O\" \t";
        NativeInbox.Page latest = await(NativeInbox.searchMessages(path, owner, query, null, 1));
        check(latest.isSuccess() && latest.messages.size() == 1 && latest.nextCursor != null
                && latest.newerCursor == null,
                "both messages in one thread match, paged newest first");
        check(latest.messages.get(0).body.equals(exactBody), "result retains exact Unicode and whitespace");
        String cursor = latest.nextCursor;
        NativeInbox.Page scoped = await(NativeInbox.searchThread(path, owner, thread, query, null, 1));
        check(scoped.isSuccess() && scoped.messages.size() == 1 && scoped.messages.get(0).body.equals(exactBody)
                && scoped.nextCursor != null && !scoped.nextCursor.equals(cursor), "distinct thread search scope");
        NativeInbox.Page second = await(NativeInbox.searchThread(path, owner, thread, query, scoped.nextCursor, 1));
        check(second.isSuccess() && second.messages.size() == 1 && second.nextCursor == null
                && second.messages.get(0).id.equals("mid.peer"), "thread search page across JNI");
        failed(await(NativeInbox.searchThread(path, owner, thread, query, cursor, 1)),
                NativeInbox.Error.READ_FAILED, "global cursor refused for thread");
        failed(await(NativeInbox.searchMessages(path, owner, query, scoped.nextCursor, 1)),
                NativeInbox.Error.READ_FAILED, "thread cursor refused for global");
        failed(await(NativeInbox.searchThread(path, owner, thread + " ", query, scoped.nextCursor, 1)),
                NativeInbox.Error.READ_FAILED, "wrong thread cannot resume");
        failed(await(NativeInbox.searchThread(path, owner, thread, query.trim(), scoped.nextCursor, 1)),
                NativeInbox.Error.READ_FAILED, "raw query must match");
        failed(await(NativeInbox.searchThread(path, "other", thread, query, null, 1)),
                NativeInbox.Error.READ_FAILED, "wrong owner cannot search thread");
        check(await(NativeInbox.searchThread(path, owner, thread + " ", query, null, 1)).messages.isEmpty(),
                "unknown thread cannot leak a global result");
        for (String invalid : new String[]{null, "", "\ud800", repeat('é', 257)}) {
            failed(await(NativeInbox.searchThread(path, owner, invalid, query, null, 1)),
                    NativeInbox.Error.INVALID_REQUEST, "malformed target never falls back to global search");
            failed(await(NativeInbox.searchThread(path, owner, thread, invalid, null, 1)),
                    NativeInbox.Error.INVALID_REQUEST, "malformed thread query");
        }
        NativeInbox.Page older = await(NativeInbox.searchMessages(path, owner, query, cursor, 1));
        check(older.isSuccess() && older.messages.size() == 1 && older.nextCursor == null
                && older.messages.get(0).id.equals("mid.peer"), "older match survives the JNI cursor round trip");
        NativeInbox.Page onlyOlder = await(NativeInbox.searchMessages(path, owner, "BODY", null, 2));
        check(onlyOlder.isSuccess() && onlyOlder.messages.size() == 1
                && onlyOlder.messages.get(0).id.equals("mid.peer"), "non-head message can be the only hit");
        NativeInbox.Page unicode = await(NativeInbox.searchMessages(path, owner, "🙂 e\u0301", null, 1));
        check(unicode.isSuccess() && unicode.messages.size() == 1 && unicode.messages.get(0).body.equals(exactBody),
                "supplementary and combining characters reach the native query");
        NativeInbox.Page literal = await(NativeInbox.searchMessages(path, owner, "%", null, 2));
        check(literal.isSuccess() && literal.messages.isEmpty() && literal.nextCursor == null,
                "wildcard characters are literal");
        failed(await(NativeInbox.searchMessages(path, owner, "O", cursor, 1)),
                NativeInbox.Error.READ_FAILED, "changing raw whitespace invalidates the cursor");
        failed(await(NativeInbox.searchMessages(path, owner, query, historyCursor, 1)),
                NativeInbox.Error.READ_FAILED, "history cursor cannot continue search");
        failed(await(NativeInbox.readHistory(path, owner, thread, cursor, 1)),
                NativeInbox.Error.READ_FAILED, "search cursor cannot continue history");
        failed(await(NativeInbox.readThreads(path, owner, cursor, 1)),
                NativeInbox.Error.READ_FAILED, "search cursor cannot continue threads");
        failed(await(NativeInbox.searchMessages(path, "8", query, null, 1)),
                NativeInbox.Error.READ_FAILED, "another owner cannot search");
        for (String invalid : new String[] {null, "", "\u2003\t ", "\ud800", repeat('q', 513), repeat('é', 257)}) {
            failed(await(NativeInbox.searchMessages(path, owner, invalid, null, 1)),
                    NativeInbox.Error.INVALID_REQUEST, "invalid or oversized query");
        }
        check(await(NativeInbox.searchMessages(path, owner, repeat('é', 256), null, 1)).isSuccess(),
                "exact UTF-8 query boundary is valid");
        failed(await(NativeInbox.searchMessages(path, owner, query, null, 101)),
                NativeInbox.Error.INVALID_REQUEST, "oversized search page");
        NativeInbox.Page start = await(NativeInbox.readFromMessage(path, owner, thread, latest.messages.get(0).id, 1));
        check(start.isSuccess() && start.messages.size() == 1 && start.messages.get(0).body.equals(exactBody)
                && start.nextCursor != null && start.newerCursor == null,
                "newest anchor has only an older continuation");
        NativeInbox.Page tail = await(NativeInbox.readHistory(path, owner, thread, start.nextCursor, 2));
        check(tail.isSuccess() && tail.messages.size() == 1 && tail.nextCursor == null
                && tail.messages.get(0).id.equals("mid.peer"), "anchored history continues normally without duplicates");
        NativeInbox.Page target = await(NativeInbox.readFromMessage(path, owner, thread, "mid.peer", 2));
        check(target.isSuccess() && target.messages.size() == 1 && target.nextCursor == null
                && target.messages.get(0).id.equals("mid.peer") && target.newerCursor != null,
                "oldest hit has only a newer continuation");
        String newer = target.newerCursor;
        NativeInbox.Page head = await(NativeInbox.readNewerHistory(path, owner, thread, newer, 1));
        check(head.isSuccess() && head.messages.size() == 1 && head.nextCursor == null
                && head.newerCursor == null && head.messages.get(0).id.equals("mid.0001:opaque")
                && head.messages.get(0).body.equals(exactBody), "newer page ends at the exact head");
        failed(await(NativeInbox.readHistory(path, owner, thread, newer, 1)),
                NativeInbox.Error.READ_FAILED, "newer cursor cannot fetch older history");
        failed(await(NativeInbox.searchMessages(path, owner, query, newer, 1)),
                NativeInbox.Error.READ_FAILED, "newer cursor cannot continue a search");
        failed(await(NativeInbox.readNewerHistory(path, owner, "another", newer, 1)),
                NativeInbox.Error.READ_FAILED, "newer cursor belongs to one thread");
        failed(await(NativeInbox.readNewerHistory(path, "8", thread, newer, 1)),
                NativeInbox.Error.READ_FAILED, "newer cursor belongs to one account");
        for (String invalid : new String[]{cursor, historyCursor, "invalid"}) {
            failed(await(NativeInbox.readNewerHistory(path, owner, thread, invalid, 1)),
                    NativeInbox.Error.READ_FAILED, "wrong cursor scope cannot read newer messages");
        }
        for (String invalid : new String[]{null, "", "\udfff", repeat('a', 4097), repeat('é', 2049)}) {
            failed(await(NativeInbox.readNewerHistory(path, owner, thread, invalid, 1)),
                    NativeInbox.Error.INVALID_REQUEST, "newer page needs a bounded nonempty cursor");
        }
        failed(await(NativeInbox.readNewerHistory(path, owner, thread, newer, 101)),
                NativeInbox.Error.INVALID_REQUEST, "newer page limit checked");
        failed(await(NativeInbox.readNewerHistory(path, owner, "", newer, 1)),
                NativeInbox.Error.INVALID_REQUEST, "newer page requires a thread");
        failed(await(NativeInbox.readFromMessage(path, owner, thread, "unknown", 2)),
                NativeInbox.Error.READ_FAILED, "missing message never falls back to latest");
        failed(await(NativeInbox.readFromMessage(path, owner, "another", "mid.peer", 2)),
                NativeInbox.Error.READ_FAILED, "message must belong to the requested thread");
        failed(await(NativeInbox.readFromMessage(path, "8", thread, "mid.peer", 2)),
                NativeInbox.Error.READ_FAILED, "message must belong to the requested owner");
        for (String invalid : new String[] {null, "", "\udfff", repeat('a', 513), repeat('é', 257)}) {
            failed(await(NativeInbox.readFromMessage(path, owner, thread, invalid, 1)),
                    NativeInbox.Error.INVALID_REQUEST, "invalid message ID");
        }
    }

    private static void failed(NativeInbox.Page page, NativeInbox.Error error, String message) {
        check(page.error == error && page.messages.isEmpty()
                && page.nextCursor == null && page.newerCursor == null, message);
    }

    private static void checkNativeRejection(Method read, String path, String owner, String cursor,
            String reason) throws Exception {
        NativeInbox.Page page = (NativeInbox.Page) read.invoke(null, path, owner, cursor, 1);
        check(page.error == NativeInbox.Error.INVALID_REQUEST && page.messages.isEmpty()
                && page.nextCursor == null, reason);
    }

    private static NativeInbox.Page await(Future<NativeInbox.Page> request) throws Exception {
        return request.get(10, TimeUnit.SECONDS);
    }

    private static String repeat(char value, int count) {
        char[] chars = new char[count];
        java.util.Arrays.fill(chars, value);
        return new String(chars);
    }

    private static void check(boolean passed, String message) {
        assertions++;
        if (!passed) {
            throw new AssertionError(message);
        }
    }
}
