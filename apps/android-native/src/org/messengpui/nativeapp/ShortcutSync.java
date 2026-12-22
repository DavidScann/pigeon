package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;

/** Which chats are offered as conversation shortcuts and share targets, and when they are changed or
 * taken away. No Android types, so a host test can drive it. */
final class ShortcutSync {
    static final int MAX = 8;
    /** How long an unchanged inbox is left before it is looked at again. */
    static final long RECHECK_MS = 10 * 60_000;
    private static final String PREFIX = "chat.";

    static final class Chat {
        final String thread, name;
        /** The version of the saved picture, or 0 for initials. */
        final long picture;
        Chat(String thread, String name, long picture) {
            this.thread = thread;
            this.name = name;
            this.picture = picture;
        }
    }

    /** One shortcut the system holds for this app, whether dynamic, cached or pinned. */
    static final class Held {
        final String id, name;
        final long picture;
        final boolean dynamic;
        Held(String id, String name, long picture, boolean dynamic) {
            this.id = id;
            this.name = name;
            this.picture = picture;
            this.dynamic = dynamic;
        }
    }

    interface Port {
        boolean previews();
        /** The newest chats of the Chats list, newest first, without pictures; null when unreadable. */
        List<Chat> recent();
        /** Whether the account can send into this chat: not deleted, left, blocked, spam or a request. */
        boolean writable(String thread);
        /** The version of the chat's saved picture, or 0. */
        long picture(String thread);
        /** The system's limit of shortcuts per activity. */
        int limit();
        /** Null when unreadable. */
        List<Held> held();
        /** Takes these away everywhere, including what the system keeps for long-lived shortcuts. */
        void remove(List<String> ids);
        /** Replaces the dynamic shortcuts, most recent first. */
        void publish(List<Chat> chats);
    }

    /** Spares the inbox reads while nothing moved. */
    static final class Gate {
        private String key;
        private long at;
        boolean due(String next, long now) {
            if (next.equals(key) && now - at < RECHECK_MS) return false;
            key = next;
            at = now;
            return true;
        }
        void reset() { key = null; }
    }

    private ShortcutSync() {}

    /** Holds numbers only, never a name. */
    static String id(String account, String thread) { return PREFIX + account + "." + thread; }

    /** The chat of a shortcut of this account, or null for any other text. */
    static String thread(String id, String account) {
        if (id == null || account == null || id.length() > 200) return null;
        String start = PREFIX + account + ".";
        if (!id.startsWith(start) || id.length() == start.length()) return null;
        for (int i = start.length(); i < id.length(); i++)
            if (id.charAt(i) < '0' || id.charAt(i) > '9') return null;
        return id.substring(start.length());
    }

    static void run(Port port, String account) {
        List<Held> held = port.held();
        if (held == null) return;
        if (!port.previews()) {
            List<String> all = new ArrayList<>();
            for (Held one : held) all.add(one.id);
            if (!all.isEmpty()) port.remove(all);
            return;
        }
        List<Chat> recent = port.recent();
        List<Chat> wanted = new ArrayList<>();
        List<String> ids = new ArrayList<>();
        int room = Math.min(MAX, port.limit());
        if (recent != null) for (Chat chat : recent) {
            if (wanted.size() >= room) break;
            String id = id(account, chat.thread);
            if (ids.contains(id) || thread(id, account) == null || !port.writable(chat.thread)) continue;
            long picture = port.picture(chat.thread);
            // A picture that cannot be asked for right now keeps the one already shown.
            if (picture == 0) for (Held one : held) if (one.id.equals(id)) picture = one.picture;
            ids.add(id);
            wanted.add(new Chat(chat.thread, chat.name, picture));
        }
        List<String> gone = new ArrayList<>();
        for (Held one : held) {
            String thread = thread(one.id, account);
            // Merely pushed out by newer chats: what the person set for it is kept.
            // With the list unreadable, nothing of this account is judged.
            if (thread == null || recent != null && !ids.contains(one.id) && !port.writable(thread)) gone.add(one.id);
        }
        if (!gone.isEmpty()) port.remove(gone);
        if (recent == null) return;
        int dynamic = 0;
        for (Held one : held) if (one.dynamic && !gone.contains(one.id)) dynamic++;
        boolean changed = dynamic != wanted.size();
        for (int i = 0; i < wanted.size() && !changed; i++) {
            Chat chat = wanted.get(i);
            boolean same = false;
            for (Held one : held) same |= one.dynamic && one.id.equals(ids.get(i)) && one.name.equals(chat.name)
                    && one.picture == chat.picture;
            changed = !same;
        }
        // Order alone is not a change: it moves with every message and updates are rate limited.
        if (changed) port.publish(wanted);
    }
}
