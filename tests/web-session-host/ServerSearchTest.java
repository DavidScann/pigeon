package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** The rules of a server search: what is asked, what is accepted and how it joins saved matches. Synthetic data. */
public final class ServerSearchTest {
    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }

    private static NativeInbox.Message saved(String id, long at) {
        return new NativeInbox.Message(id, "42", "8", "saved", at);
    }

    /** State, more, then five strings for each match; "id@time" is not saved, "+id@time" is. */
    private static String[] answer(String state, boolean more, String... hits) {
        List<String> out = new ArrayList<>(Arrays.asList(state, more ? "1" : "0"));
        for (String hit : hits) {
            boolean here = hit.startsWith("+");
            String[] parts = hit.substring(here ? 1 : 0).split("@");
            out.addAll(Arrays.asList(parts[0], parts[1], "Sender", "snippet", here ? "1" : "0"));
        }
        return out.toArray(new String[0]);
    }

    private static String ids(List<NativeInbox.Message> rows) {
        StringBuilder out = new StringBuilder();
        for (NativeInbox.Message row : rows) out.append(out.length() == 0 ? "" : " ").append(row.id);
        return out.toString();
    }

    public static void main(String[] args) {
        wanted();
        merge();
        answers();
        paging();
        rereading();
        allChats();
        System.out.println("ServerSearchTest passed");
    }

    private static void allChats() {
        ServerSearch search = ServerSearch.started("", "ab", 1).answered(1, new String[] {"done", "0",
                "42", "20", "Pat", "", "2", "43", "40", "", "only text", "1", "44", "30", "Lee", "", "7", "45", "1", "Bad", "", "x"});
        check("chat:43 chat:44 chat:42".equals(ids(search.hits)), "chats, newest first: " + ids(search.hits));
        NativeInbox.Message one = search.hits.get(0), many = search.hits.get(1);
        check("only text".equals(one.body) && "Chat".equals(one.chat) && "7 matches on Messenger".equals(many.body)
                && "Lee".equals(many.chat) && "44".equals(many.threadId)
                && many.serverMatch == NativeInbox.Message.MATCH_CHAT, "what each says");
        check("chat:43 e chat:44 c".equals(ids(ServerSearch.merge(Arrays.asList(saved("e", 35), saved("c", 5)), search.hits))),
                "a chat whose matches are all listed is left out");
        check("chat:43 chat:44 chat:42 e".equals(ids(ServerSearch.merge(Arrays.asList(saved("e", 5)), search.hits))), "one of two is not all");
    }

    private static void wanted() {
        check(ServerSearch.PAUSE_MS >= 600, "a word typed at normal speed must not ask twice");
        check("ab".equals(ServerSearch.wanted(" \u00a0ab\u3000\n")), "trimmed as Rust trims");
        for (String bad : new String[]{null, "", "a", "  a  ", "a\nb", "a\u0000b", "\uD83D\uDE42"}) {
            check(ServerSearch.wanted(bad) == null, "not asked: " + bad);
        }
        check(ServerSearch.wanted("\uD83D\uDE42\uD83D\uDE42") != null, "two code points");
        char[] long_ = new char[ServerSearch.MAX_CHARS];
        Arrays.fill(long_, 'x');
        check(ServerSearch.wanted(new String(long_)) != null, "at the cap");
        check(ServerSearch.wanted(new String(long_) + "x") == null, "over the cap");
    }

    private static void merge() {
        List<NativeInbox.Message> local = Arrays.asList(saved("e", 50), saved("c", 30), saved("a", 10));
        ServerSearch search = ServerSearch.started("42", "ab", 1)
                .answered(1, answer("done", false, "b@20", "f@60", "+c@30", "d@40", "z@5", "x@30", "+a@10"));
        check("f d x c b a z".equals(ids(search.hits)), "sorted newest first, ties by ID: " + ids(search.hits));
        check("f e d c x b a z".equals(ids(ServerSearch.merge(local, search.hits))),
                "newest first, saved wins a tie and a duplicate: " + ids(ServerSearch.merge(local, search.hits)));
        List<NativeInbox.Message> merged = ServerSearch.merge(local, search.hits);
        check(merged.get(3) == local.get(1) && merged.get(6) == local.get(2), "the saved row stands for both");
        check(merged.get(0).serverMatch == NativeInbox.Message.MATCH_ELSEWHERE
                && merged.get(1).serverMatch == NativeInbox.Message.SAVED_ROW, "where each came from");
        check(ServerSearch.merge(local, ServerSearch.started("42", "ab", 1).hits) == local, "nothing to add");
        check(ids(ServerSearch.merge(new ArrayList<>(), search.hits)).startsWith("f d "), "no saved matches");
        NativeInbox.Message copy = merged.get(0).with(null, null);
        check(copy.serverMatch == NativeInbox.Message.MATCH_ELSEWHERE, "kept by local projections");
    }

    private static void answers() {
        ServerSearch open = ServerSearch.started("42", "ab", 7);
        check(open.status == ServerSearch.Status.PENDING && open.covers("42", "ab"), "open");
        check(!open.covers("42", "abc") && !open.covers("43", "ab"), "another query or chat");
        check(open.answered(6, answer("done", false, "a@1")) == open, "an answer to an older search is dropped");
        check(open.answered(7, null) == open, "still open");
        ServerSearch done = open.answered(7, answer("done", false, "+a@1", "a@1"));
        check(done.status == ServerSearch.Status.DONE && done.hits.size() == 1
                && done.hits.get(0).serverMatch == NativeInbox.Message.MATCH_SAVED
                && "42".equals(done.hits.get(0).threadId) && "Sender".equals(done.hits.get(0).senderName),
                "read once each");
        check(done.answered(7, answer("done", false, "b@2")) == done, "a second answer is dropped");
        check(done.covers("42", "ab"), "not asked again");
        ServerSearch offline = ServerSearch.started("42", "ab", 0);
        check(offline.status == ServerSearch.Status.FAILED && !offline.covers("42", "ab")
                && !offline.canRetryPage() && !offline.canLoadMore(), "no session: may be asked again");
        for (String[] broken : new String[][]{{}, {"done"}, {"done", "0", "a"}}) {
            check(open.answered(7, broken).status == ServerSearch.Status.FAILED, "unreadable answer");
        }
        check(open.answered(7, new String[]{"done", "0", "a", "soon", "", "text", "0", "", "1", "", "t", "0"})
                .hits.isEmpty(), "unreadable matches are skipped");
        check(open.answered(7, answer("failed", false)).status == ServerSearch.Status.FAILED, "refused");
        check(open.answered(7, answer("unsupported", false)).status == ServerSearch.Status.UNSUPPORTED,
                "not a chat the server is asked about");
    }

    private static void paging() {
        ServerSearch first = ServerSearch.started("42", "ab", 3).answered(3, answer("done", true, "a@9"));
        check(first.canLoadMore() && !first.canRetryPage(), "more to read");
        ServerSearch next = first.loading();
        check(next.status == ServerSearch.Status.PENDING && !next.canLoadMore() && next.hits.size() == 1,
                "one page at a time, the first stays");
        ServerSearch failed = next.answered(3, answer("failed", true, "a@9"));
        check(failed.canRetryPage() && !failed.canLoadMore() && failed.hits.size() == 1, "kept, retry by hand");
        check(next.answered(3, answer("failed", false)).hits.size() == 1, "a forgotten search keeps them too");
        ServerSearch last = failed.loading().answered(3, answer("done", false, "a@9", "b@8"));
        check(!last.canLoadMore() && "a b".equals(ids(last.hits)), "both pages");
        String[] many = new String[ServerSearch.MAX_HITS + 1];
        for (int i = 0; i < many.length; i++) many[i] = "m" + i + "@" + (i + 1);
        ServerSearch full = ServerSearch.started("42", "ab", 4).answered(4, answer("done", true, many));
        check(full.hits.size() == ServerSearch.MAX_HITS && !full.canLoadMore(), "bounded");
    }

    private static void rereading() {
        ServerSearch done = ServerSearch.started("42", "ab", 5).answered(5, answer("done", true, "a@9", "b@8"));
        check(done.reread(5, answer("done", true, "a@9", "b@8")) == done, "unchanged");
        check(done.reread(4, answer("done", true)) == done, "another search");
        check(done.reread(5, answer("failed", false)) == done, "a forgotten search changes nothing");
        check(done.reread(5, null) == done, "no answer");
        ServerSearch less = done.reread(5, answer("done", true, "b@8"));
        check("b".equals(ids(less.hits)) && less.status == ServerSearch.Status.DONE, "an unsent one is gone");
        check(done.reread(5, answer("done", true)).hits.isEmpty(), "all gone");
        check("a b".equals(ids(done.hits)), "immutable");
        ServerSearch open = done.loading();
        check(open.reread(5, answer("done", true)) == open, "an open search is answered, not reread");
    }
}
