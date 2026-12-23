package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import org.messengpui.nativeapp.NotificationPlanner.Notice;

/** Reconcile just the lines still posted for each chat. Older rows outside the
 * notification are never pulled back in when a line is read or withdrawn.
 * A chat also keeps what was replied from its notification, apart from the
 * received lines: those are rechecked against the inbox, replies are not. */
final class ActiveNotices {
    // Leave space for the sync status, the group summary, one ringing call and recent misses.
    static final int LINES = 6, CHATS = 43, MISSED = 4;
    private final Map<String,List<Notice>> shown = new LinkedHashMap<>();
    // One token per fresh post. Quiet edits retain it so a delayed swipe
    // also removes an edit racing that swipe, but never a newer message.
    private final Map<String,String> dismissals = new LinkedHashMap<>();
    private final Map<String,Answer> answers = new HashMap<>();
    // Reactions to the person's own messages, by line ID. Kept apart from the received lines,
    // which are rechecked against the inbox as messages.
    private final Map<String,Map<String,Reaction>> reactions = new HashMap<>();
    private String owner;

    private static final class Reaction {
        /** The store's number, to ask whether it still stands. */
        final long seq;
        final Notice notice;
        Reaction(long seq, Notice notice) {
            this.seq = seq;
            this.notice = notice;
        }
    }

    /** A reply that is on its way, or one that did not arrive. A confirmed one becomes a line. */
    static final class Reply {
        final ReplyOutbox.Result result;
        /** Null when previews are hidden or the text is no longer known. */
        final String text, title;
        final long atMs;
        Reply(ReplyOutbox.Result result, String text, String title, long atMs) {
            this.result = result;
            this.text = text;
            this.title = title;
            this.atMs = atMs;
        }
    }

    private static final class Answer {
        Reply reply;
        final List<Notice> sent = new ArrayList<>();
        /** The unused identity of the Reply action, minted when one is shown. */
        String token;
        /** The same for Like, which is a second way to send one reply. */
        String likeToken;
        boolean offered;
    }

    static final class Update {
        final String thread;
        final List<Notice> previous, next;
        Update(String thread, List<Notice> previous, List<Notice> next) {
            this.thread = thread;
            this.previous = previous;
            this.next = next;
        }
    }

    /** A snapshot carries immutable, per-conversation identity across a worker
     * read. A tap or dismiss during the read must win over the old result. */
    static final class Snapshot {
        final Map<String,List<Notice>> chats;
        private Snapshot(Map<String,List<Notice>> chats) { this.chats = chats; }

        List<String> ids() {
            List<String> ids = new ArrayList<>();
            for (List<Notice> list : chats.values()) for (Notice n : list) ids.add(n.id);
            return ids;
        }

        List<Update> reconcile(List<Notice> rows) {
            Map<String,Notice> byId = new LinkedHashMap<>();
            for (Notice n : rows) byId.put(n.id,n);
            List<Update> updates = new ArrayList<>();
            for (Map.Entry<String,List<Notice>> entry : chats.entrySet()) {
                List<Notice> next = new ArrayList<>();
                boolean changed = false;
                for (Notice old : entry.getValue()) {
                    Notice current = byId.get(old.id);
                    if (current == null || !old.threadId.equals(current.threadId)
                            || !old.senderId.equals(current.senderId) || old.timestampMs != current.timestampMs) {
                        changed = true;
                        continue;
                    }
                    // A line originally posted without a preview must stay
                    // private when the setting is turned back on.
                    if (old.body == null) { next.add(old); continue; }
                    changed |= !Objects.equals(current.body,old.body) || !Objects.equals(current.title,old.title)
                            || !Objects.equals(current.senderName,old.senderName) || current.forViewer != old.forViewer;
                    next.add(current);
                }
                if (changed) updates.add(new Update(entry.getKey(),entry.getValue(),Collections.unmodifiableList(next)));
            }
            return updates;
        }
    }

    boolean switchOwner(String account) {
        if (Objects.equals(owner,account)) return false;
        boolean changed = owner != null;
        shown.clear();
        dismissals.clear();
        answers.clear();
        reactions.clear();
        owner = account;
        return changed;
    }

    boolean belongsTo(String account) { return owner != null && owner.equals(account); }
    boolean tracks(String thread) { return shown.containsKey(thread); }
    boolean empty() { return shown.isEmpty(); }
    java.util.Set<String> threads() { return new java.util.HashSet<>(shown.keySet()); }
    void clear() { owner = null; shown.clear(); dismissals.clear(); answers.clear(); reactions.clear(); }
    void remove(String thread) {
        shown.remove(thread);
        dismissals.remove(thread);
        answers.remove(thread);
        reactions.remove(thread);
    }
    boolean bound() { return owner != null; }
    String owner() { return owner; }
    String token(String thread) { return dismissals.get(thread); }

    String dismiss(String token) {
        if (token == null || token.isEmpty()) return null;
        String target = null;
        for (Map.Entry<String,String> entry : dismissals.entrySet()) {
            if (token.equals(entry.getValue())) { target = entry.getKey(); break; }
        }
        if (target != null) remove(target);
        return target;
    }

    /** No text or names are retained when previews are disabled. */
    static List<Notice> privateLines(List<Notice> lines) {
        List<Notice> result = new ArrayList<>(lines.size());
        for (Notice n : lines)
            result.add(new Notice(n.id,n.threadId,n.senderId,null,n.timestampMs,null,null,n.expiresMs,n.forViewer));
        return result;
    }

    Snapshot snapshot(java.util.Set<String> active) {
        shown.keySet().retainAll(active);
        dismissals.keySet().retainAll(shown.keySet());
        answers.keySet().retainAll(shown.keySet());
        reactions.keySet().retainAll(shown.keySet());
        return new Snapshot(new LinkedHashMap<>(shown));
    }

    boolean apply(Update change) {
        if (shown.get(change.thread) != change.previous) return false;
        // Reading the received lines must not hide that a reply did not arrive.
        if (change.next.isEmpty() && reply(change.thread) == null && !reactions.containsKey(change.thread))
            remove(change.thread);
        else shown.put(change.thread, change.next);
        return true;
    }

    String oldestToEvict(String thread) {
        return shown.size() >= CHATS && !shown.containsKey(thread) ? shown.keySet().iterator().next() : null;
    }

    List<Notice> append(String thread, List<Notice> fresh, boolean active) {
        List<Notice> old = shown.get(thread);
        Answer kept = active ? answers.get(thread) : null;
        Map<String,Reaction> reacted = active ? reactions.get(thread) : null;
        remove(thread);
        Map<String, Notice> seen = new LinkedHashMap<>();
        if (active && old!=null) for (Notice n : old) seen.put(n.id, n);
        for (Notice n : fresh) {
            if (thread.equals(n.threadId) && !n.senderId.equals(owner)) seen.put(n.id,n);
        }
        List<Notice> ordered = new ArrayList<>(seen.values());
        ordered.sort(Comparator.comparing(Notice::position));
        if (ordered.size()>LINES) ordered.subList(0,ordered.size()-LINES).clear();
        List<Notice> result = Collections.unmodifiableList(ordered);
        if (!result.isEmpty()) {
            String oldest = oldestToEvict(thread);
            if (oldest != null) remove(oldest);
            shown.put(thread,result);
            dismissals.put(thread, java.util.UUID.randomUUID().toString());
            if (kept != null) answers.put(thread, kept);
            if (reacted != null) reactions.put(thread, reacted);
        }
        return result;
    }

    // ---- reactions -----------------------------------------------------------------------------

    /** Adds a reaction to its chat's notification, which then counts as newly posted. The caller
     * makes room first, as for a new post, and drops a chat whose notification is gone. */
    void react(long seq, Notice notice) {
        String thread = notice.threadId;
        if (notice.senderId.equals(owner)) return;
        List<Notice> received = shown.get(thread);
        if (received == null) {
            String oldest = oldestToEvict(thread);
            if (oldest != null) remove(oldest);
            received = Collections.<Notice>emptyList();
        }
        shown.remove(thread);
        shown.put(thread, received);
        dismissals.put(thread, java.util.UUID.randomUUID().toString());
        Map<String,Reaction> held = reactions.get(thread);
        if (held == null) reactions.put(thread, held = new LinkedHashMap<>());
        held.remove(notice.id);
        held.put(notice.id, new Reaction(seq, notice));
        while (held.size() > LINES) held.remove(held.keySet().iterator().next());
    }

    /** The numbers of the reactions shown, to ask which of them still stand. */
    long[] reactionNumbers() {
        List<Long> found = new ArrayList<>();
        for (Map<String,Reaction> held : reactions.values())
            for (Reaction reaction : held.values()) found.add(reaction.seq);
        long[] numbers = new long[found.size()];
        for (int i = 0; i < numbers.length; i++) numbers[i] = found.get(i);
        return numbers;
    }

    /**
     * Takes back the reactions that were asked about and no longer stand.
     *
     * @return the chats that changed. One with nothing left to show is no longer tracked.
     */
    List<String> unreact(long[] asked, java.util.Set<Long> standing) {
        java.util.Set<Long> gone = new java.util.HashSet<>();
        for (long seq : asked) if (!standing.contains(seq)) gone.add(seq);
        List<String> changed = new ArrayList<>();
        for (String thread : new ArrayList<>(reactions.keySet())) {
            Map<String,Reaction> held = reactions.get(thread);
            boolean taken = false;
            for (java.util.Iterator<Reaction> each = held.values().iterator(); each.hasNext();)
                if (gone.contains(each.next().seq)) {
                    each.remove();
                    taken = true;
                }
            if (!taken) continue;
            changed.add(thread);
            if (!held.isEmpty()) continue;
            reactions.remove(thread);
            if (shown.get(thread).isEmpty() && reply(thread) == null) remove(thread);
        }
        return changed;
    }

    /** Whether nothing but reactions is new in this chat: no message, no reply of the person's. */
    boolean onlyReactions(String thread) {
        List<Notice> received = shown.get(thread);
        Answer answer = answers.get(thread);
        return reactions.containsKey(thread) && received != null && received.isEmpty()
                && (answer == null || answer.reply == null && answer.sent.isEmpty());
    }

    // ---- replies -------------------------------------------------------------------------------

    Reply reply(String thread) {
        Answer answer = answers.get(thread);
        return answer == null ? null : answer.reply;
    }

    /** Puts a reply's progress on the chat. A chat no longer tracked starts over with no lines;
     * the caller makes room for it first, as for a new post. */
    void reply(String thread, ReplyOutbox.Result result, String text, long atMs) {
        List<Notice> lines = shown.get(thread);
        if (lines == null) {
            String oldest = oldestToEvict(thread);
            if (oldest != null) remove(oldest);
            shown.put(thread, Collections.<Notice>emptyList());
            dismissals.put(thread, java.util.UUID.randomUUID().toString());
            lines = shown.get(thread);
        }
        Answer answer = answer(thread);
        String title = answer.reply == null ? null : answer.reply.title;
        if (!lines.isEmpty()) {
            Notice newest = lines.get(lines.size()-1);
            title = newest.title != null ? newest.title : newest.senderName;
        }
        answer.reply = new Reply(result, text, title, atMs);
    }

    /** The server confirmed a reply: it joins the conversation as the person's own line. */
    void sent(String thread, String id, String text, long atMs) {
        if (!shown.containsKey(thread)) return;
        Answer answer = answer(thread);
        answer.reply = null;
        // Previews are hidden: there are no words to add.
        if (text == null) return;
        answer.sent.add(new Notice(id, thread, owner, text, atMs, null, null));
        while (answer.sent.size() > LINES) answer.sent.remove(0);
    }

    /** Received lines, reactions and confirmed replies, oldest first. */
    List<Notice> lines(String thread) {
        List<Notice> result = new ArrayList<>();
        List<Notice> received = shown.get(thread);
        if (received != null) result.addAll(received);
        Answer answer = answers.get(thread);
        if (answer != null) result.addAll(answer.sent);
        Map<String,Reaction> held = reactions.get(thread);
        if (held != null) for (Reaction reaction : held.values()) result.add(reaction.notice);
        result.sort(Comparator.comparing(Notice::position));
        if (result.size() > LINES) result.subList(0, result.size()-LINES).clear();
        return result;
    }

    /** The newest received message the notification shows. Mark as read stops there. */
    String newestReceived(String thread) {
        List<Notice> received = shown.get(thread);
        return received == null || received.isEmpty() ? null : received.get(received.size()-1).id;
    }

    /** Whether every received line shown is meant for the person, and nothing else was added by
     * others: what a muted chat may keep showing. */
    boolean onlyForViewer(String thread) {
        List<Notice> received = shown.get(thread);
        if (received == null || received.isEmpty() || reactions.containsKey(thread)) return false;
        for (Notice n : received) if (!n.forViewer) return false;
        return true;
    }

    /** Records whether this chat can be replied to. True when the Reply action appears or goes. */
    boolean offer(String thread, boolean replyable) {
        if (!shown.containsKey(thread)) return false;
        Answer answer = answer(thread);
        boolean changed = answer.offered != replyable;
        answer.offered = replyable;
        return changed;
    }

    /** The identity for a Reply action, or null when none is shown: the chat cannot be written to,
     * a reply is still on its way, or nobody knows whether the last one arrived. */
    String replyToken(String thread) {
        Answer answer = answers.get(thread);
        if (answer == null || !answer.offered
                || answer.reply != null && !answer.reply.result.notSent()) return null;
        if (answer.token == null) answer.token = java.util.UUID.randomUUID().toString();
        return answer.token;
    }

    /** The identity for a Like action, or null: wherever Reply is offered and someone's message is
     * shown to be liked. */
    String likeToken(String thread) {
        List<Notice> received = shown.get(thread);
        if (received == null || received.isEmpty() || replyToken(thread) == null) return null;
        Answer answer = answers.get(thread);
        if (answer.likeToken == null) answer.likeToken = java.util.UUID.randomUUID().toString();
        return answer.likeToken;
    }

    /** A Reply or Like action is used once. The next one gets a new identity. */
    void used(String thread, String token) {
        Answer answer = answers.get(thread);
        if (answer == null || token == null) return;
        if (token.equals(answer.token)) answer.token = null;
        if (token.equals(answer.likeToken)) answer.likeToken = null;
    }

    private Answer answer(String thread) {
        Answer answer = answers.get(thread);
        if (answer == null) answers.put(thread, answer = new Answer());
        return answer;
    }
}
