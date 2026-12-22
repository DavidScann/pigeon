package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import org.messengpui.nativeapp.NotificationPlanner.Notice;

/** Reconcile just the lines still posted for each chat. Older rows outside the
 * notification are never pulled back in when a line is read or withdrawn. */
final class ActiveNotices {
    // Leave space for the sync status, one ringing call and recent misses.
    static final int LINES = 6, CHATS = 44, MISSED = 4;
    private final Map<String,List<Notice>> shown = new LinkedHashMap<>();
    // One token per fresh post. Quiet edits retain it so a delayed swipe
    // also removes an edit racing that swipe, but never a newer message.
    private final Map<String,String> dismissals = new LinkedHashMap<>();
    private String owner;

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
                            || !Objects.equals(current.senderName,old.senderName);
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
        owner = account;
        return changed;
    }

    boolean belongsTo(String account) { return owner != null && owner.equals(account); }
    boolean tracks(String thread) { return shown.containsKey(thread); }
    boolean empty() { return shown.isEmpty(); }
    java.util.Set<String> threads() { return new java.util.HashSet<>(shown.keySet()); }
    void clear() { owner = null; shown.clear(); dismissals.clear(); }
    void remove(String thread) { shown.remove(thread); dismissals.remove(thread); }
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
            result.add(new Notice(n.id,n.threadId,n.senderId,null,n.timestampMs,null,null));
        return result;
    }

    Snapshot snapshot(java.util.Set<String> active) {
        shown.keySet().retainAll(active);
        dismissals.keySet().retainAll(shown.keySet());
        return new Snapshot(new LinkedHashMap<>(shown));
    }

    boolean apply(Update change) {
        if (shown.get(change.thread) != change.previous) return false;
        if (change.next.isEmpty()) remove(change.thread);
        else shown.put(change.thread, change.next);
        return true;
    }

    String oldestToEvict(String thread) {
        return shown.size() >= CHATS && !shown.containsKey(thread) ? shown.keySet().iterator().next() : null;
    }

    List<Notice> append(String thread, List<Notice> fresh, boolean active) {
        List<Notice> old = shown.get(thread);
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
        }
        return result;
    }
}
