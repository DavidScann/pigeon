package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * The server part of a search of one unencrypted chat, or of all with an empty {@link #thread}: what was asked, what came back and how it joins the
 * saved matches. Immutable. Its matches are kept in memory only and are never written to the inbox.
 */
final class ServerSearch {
    /** A pause this long counts as done typing, so that a word typed at normal speed asks once. */
    static final long PAUSE_MS = 800;
    static final long POLL_MS = 300;
    static final int MIN_CHARS = 2, MAX_CHARS = 128, MAX_HITS = 500;
    private static final int FIELDS = 5;

    enum Status { PENDING, DONE, FAILED, UNSUPPORTED }

    final String thread, query;
    /** The native search number, or 0 when nothing could be asked. */
    final long ticket;
    final Status status;
    /** Newest first, each message once. */
    final List<NativeInbox.Message> hits;
    final boolean more;

    private ServerSearch(String thread, String query, long ticket, Status status,
            List<NativeInbox.Message> hits, boolean more) {
        this.thread = thread;
        this.query = query;
        this.ticket = ticket;
        this.status = status;
        this.hits = hits;
        this.more = more;
    }

    /** The text to ask the server for, or null when it is too short, too long or not one line. */
    static String wanted(String raw) {
        if (raw == null) return null;
        int start = 0, end = raw.length();
        while (start < end && space(raw.charAt(start))) start++;
        while (end > start && space(raw.charAt(end - 1))) end--;
        String text = raw.substring(start, end);
        int length = text.codePointCount(0, text.length());
        if (length < MIN_CHARS || length > MAX_CHARS) return null;
        for (int i = 0; i < text.length(); i++) if (Character.isISOControl(text.charAt(i))) return null;
        return text;
    }

    // What Rust's str::trim removes.
    private static boolean space(char c) {
        return Character.isSpaceChar(c) || c >= '\t' && c <= '\r' || c == '\u0085';
    }

    static ServerSearch started(String thread, String query, long ticket) {
        return new ServerSearch(thread, query, ticket, ticket > 0 ? Status.PENDING : Status.FAILED,
                Collections.emptyList(), false);
    }

    /** Whether this query was asked and nothing is left to do by asking it again. */
    boolean covers(String thread, String query) {
        return this.thread.equals(thread) && this.query.equals(query) && status != Status.FAILED;
    }

    boolean canLoadMore() { return status == Status.DONE && more && hits.size() < MAX_HITS; }

    /** A later page failed: the person can ask for that page again. */
    boolean canRetryPage() { return status == Status.FAILED && more && !hits.isEmpty(); }

    ServerSearch loading() { return with(Status.PENDING, hits, more); }

    ServerSearch failed() { return with(Status.FAILED, hits, more); }

    private ServerSearch with(Status status, List<NativeInbox.Message> hits, boolean more) {
        return new ServerSearch(thread, query, ticket, status, hits, more);
    }

    /** The answer to the open request. Null means it is still open. An answer to anything else is dropped. */
    ServerSearch answered(long ticket, String[] result) {
        if (ticket != this.ticket || status != Status.PENDING || result == null) return this;
        List<NativeInbox.Message> found = read(result);
        if (found == null) return failed();
        switch (result[0]) {
            case "done": return with(Status.DONE, found, "1".equals(result[1]));
            case "unsupported": return with(Status.UNSUPPORTED, Collections.emptyList(), false);
            // A failed page keeps what earlier pages brought.
            default: return with(Status.FAILED, found.isEmpty() ? hits : found, "1".equals(result[1]));
        }
    }

    /** A finished search read again: a match whose message was unsent or removed is gone from it. */
    ServerSearch reread(long ticket, String[] result) {
        if (ticket != this.ticket || status == Status.PENDING || result == null) return this;
        List<NativeInbox.Message> found = read(result);
        // A search the session no longer knows says nothing about its matches.
        if (found == null || found.isEmpty() && !"done".equals(result[0])) return this;
        return same(found, hits) ? this : with(status, found, more);
    }

    private List<NativeInbox.Message> read(String[] result) {
        if (result.length < 2 || (result.length - 2) % FIELDS != 0 || result[0] == null) return null;
        List<NativeInbox.Message> found = new ArrayList<>();
        Set<String> seen = new HashSet<>();
        for (int i = 2; i < result.length && found.size() < MAX_HITS; i += FIELDS) {
            String id = result[i], time = result[i + 1], sender = result[i + 2], snippet = result[i + 3];
            if (id == null || id.isEmpty() || time == null || sender == null || snippet == null) continue;
            long at;
            try {
                at = Long.parseLong(time);
            } catch (NumberFormatException ignored) {
                continue;
            }
            if (!seen.add(id)) continue;
            if (thread.isEmpty()) {
                NativeInbox.Message chat = chat(id, at, sender, snippet, result[i + 4]);
                if (chat != null) found.add(chat);
                continue;
            }
            NativeInbox.Message hit = new NativeInbox.Message(id, thread, "", snippet, at, null,
                    NativeInbox.Activity.EMPTY, null, false, -1, sender.isEmpty() ? null : sender, false,
                    NativeInbox.KIND_TEXT, false, false, null);
            hit.serverMatch = "1".equals(result[i + 4])
                    ? NativeInbox.Message.MATCH_SAVED : NativeInbox.Message.MATCH_ELSEWHERE;
            found.add(hit);
        }
        Collections.sort(found, NEWEST);
        return Collections.unmodifiableList(found);
    }

    /** A chat the server found messages in: how many, or the text of the only one. */
    private static NativeInbox.Message chat(String thread, long at, String name, String only, String count) {
        int matches;
        try {
            matches = Integer.parseInt(count);
        } catch (NumberFormatException | NullPointerException ignored) {
            return null;
        }
        NativeInbox.Message chat = new NativeInbox.Message("chat:" + thread, thread, "",
                matches == 1 && !only.isEmpty() ? only : matches + (matches == 1 ? " match on Messenger" : " matches on Messenger"),
                at);
        chat.chat = name.isEmpty() ? "Chat" : name;
        chat.serverMatch = NativeInbox.Message.MATCH_CHAT;
        chat.matches = matches;
        return chat;
    }

    private static final Comparator<NativeInbox.Message> NEWEST = (a, b) -> a.timestampMs != b.timestampMs
            ? Long.compare(b.timestampMs, a.timestampMs) : b.id.compareTo(a.id);

    private static boolean same(List<NativeInbox.Message> a, List<NativeInbox.Message> b) {
        if (a.size() != b.size()) return false;
        for (int i = 0; i < a.size(); i++) {
            if (!a.get(i).id.equals(b.get(i).id) || a.get(i).serverMatch != b.get(i).serverMatch
                    || a.get(i).matches != b.get(i).matches) return false;
        }
        return true;
    }

    /**
     * One list, newest first. {@code saved} keeps its own order, a server match of a saved match is left out,
     * and a server match goes before the first older saved one. A chat is left out when as many of its
     * messages are listed already.
     */
    static List<NativeInbox.Message> merge(List<NativeInbox.Message> saved, List<NativeInbox.Message> hits) {
        if (hits.isEmpty()) return saved;
        Set<String> ids = new HashSet<>();
        Map<String, Integer> listed = new HashMap<>();
        for (NativeInbox.Message row : saved) {
            ids.add(row.id);
            listed.merge(row.threadId, 1, Integer::sum);
        }
        for (NativeInbox.Message hit : hits)
            if (hit.serverMatch == NativeInbox.Message.MATCH_CHAT
                    && listed.getOrDefault(hit.threadId, 0) >= hit.matches) ids.add(hit.id);
        List<NativeInbox.Message> out = new ArrayList<>(saved.size() + hits.size());
        int next = 0;
        for (NativeInbox.Message row : saved) {
            for (; next < hits.size() && hits.get(next).timestampMs > row.timestampMs; next++) {
                if (!ids.contains(hits.get(next).id)) out.add(hits.get(next));
            }
            out.add(row);
        }
        for (; next < hits.size(); next++) if (!ids.contains(hits.get(next).id)) out.add(hits.get(next));
        return Collections.unmodifiableList(out);
    }
}
