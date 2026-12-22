package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

public final class ShortcutSyncTest {
    /** A shortcut service and inbox in memory. */
    private static final class Fake implements ShortcutSync.Port {
        boolean previews = true, unreadable, limited;
        final List<ShortcutSync.Chat> inbox = new ArrayList<>();
        final Set<String> closed = new HashSet<>();
        final Map<String,Long> pictures = new HashMap<>();
        final Map<String,ShortcutSync.Held> system = new java.util.LinkedHashMap<>();
        int limit = 15, publishes;
        final List<String> removed = new ArrayList<>();

        Fake chats(String... threads) {
            inbox.clear();
            for (String thread : threads) inbox.add(new ShortcutSync.Chat(thread, "name" + thread, 0));
            return this;
        }
        @Override public boolean previews() { return previews; }
        @Override public List<ShortcutSync.Chat> recent() { return unreadable ? null : new ArrayList<>(inbox); }
        @Override public boolean writable(String thread) { return !closed.contains(thread); }
        @Override public long picture(String thread) { return pictures.containsKey(thread) ? pictures.get(thread) : 0; }
        @Override public int limit() { return limit; }
        @Override public List<ShortcutSync.Held> held() { return new ArrayList<>(system.values()); }
        @Override public void remove(List<String> ids) {
            removed.addAll(ids);
            for (String id : ids) system.remove(id);
        }
        @Override public void publish(List<ShortcutSync.Chat> chats) {
            publishes++;
            if (limited) return;
            // As Android does: the rest stop being dynamic but stay cached.
            for (Map.Entry<String,ShortcutSync.Held> entry : system.entrySet()) {
                ShortcutSync.Held old = entry.getValue();
                entry.setValue(new ShortcutSync.Held(old.id, old.name, old.picture, false));
            }
            for (ShortcutSync.Chat chat : chats) {
                String id = ShortcutSync.id("100", chat.thread);
                system.put(id, new ShortcutSync.Held(id, chat.name, chat.picture, true));
            }
        }
        List<String> dynamic() {
            List<String> threads = new ArrayList<>();
            for (ShortcutSync.Held one : system.values())
                if (one.dynamic) threads.add(ShortcutSync.thread(one.id, "100"));
            java.util.Collections.sort(threads);
            return threads;
        }
        void run() { ShortcutSync.run(this, "100"); }
    }

    private static void check(boolean value, String what) {
        if (!value) throw new AssertionError(what);
    }

    private static String id(String thread) { return ShortcutSync.id("100", thread); }

    public static void main(String[] args) {
        selection();
        unchanged();
        hiding();
        accounts();
        removal();
        ids();
        gate();
        System.out.println("ShortcutSyncTest passed");
    }

    private static void selection() {
        Fake fake = new Fake().chats("1", "2", "3", "4", "5", "6", "7", "8", "9", "10");
        fake.closed.add("2");
        fake.run();
        check(fake.dynamic().equals(Arrays.asList("1", "3", "4", "5", "6", "7", "8", "9")), "eight newest writable");
        Fake small = new Fake().chats("1", "2", "3");
        small.limit = 2;
        small.run();
        check(small.dynamic().equals(Arrays.asList("1", "2")), "the system limit");
        Fake displaced = new Fake().chats("1", "2");
        displaced.limit = 2;
        displaced.run();
        displaced.chats("3", "1", "2").run();
        check(displaced.dynamic().equals(Arrays.asList("1", "3")), "newer chat takes the last place");
        check(displaced.removed.isEmpty() && displaced.system.containsKey(id("2")), "a displaced chat stays cached");
    }

    private static void unchanged() {
        Fake fake = new Fake().chats("1", "2");
        fake.run();
        fake.run();
        fake.chats("2", "1").run();
        check(fake.publishes == 1 && fake.removed.isEmpty(), "nothing changed, nothing published");
        fake.inbox.set(0, new ShortcutSync.Chat("2", "other", 0));
        fake.run();
        check(fake.publishes == 2, "a new name");
        fake.pictures.put("1", 7L);
        fake.run();
        check(fake.publishes == 3, "a new picture");
        fake.pictures.clear();
        fake.run();
        check(fake.publishes == 3, "an unknown picture keeps the shown one");
        fake.limited = true;
        fake.chats("1", "2", "3").run();
        fake.limited = false;
        fake.run();
        check(fake.publishes == 5 && fake.dynamic().size() == 3, "a refused update is tried again");
        fake.unreadable = true;
        fake.run();
        check(fake.publishes == 5 && fake.removed.isEmpty(), "an unreadable inbox changes nothing");
        Fake empty = new Fake();
        empty.run();
        check(empty.publishes == 0, "no chats, no call");
    }

    private static void hiding() {
        Fake fake = new Fake().chats("1", "2", "3");
        fake.limit = 2;
        fake.run();
        fake.chats("3", "1", "2").run();
        fake.previews = false;
        fake.run();
        check(fake.system.isEmpty() && fake.removed.size() == 3, "hidden previews remove dynamic and cached");
        fake.run();
        fake.chats("4").run();
        check(fake.publishes == 2 && fake.system.isEmpty(), "hidden previews publish none");
        fake.previews = true;
        fake.run();
        check(fake.dynamic().equals(Arrays.asList("4")), "back with previews");
    }

    private static void accounts() {
        Fake fake = new Fake().chats("1");
        String other = ShortcutSync.id("200", "1");
        fake.system.put(other, new ShortcutSync.Held(other, "name1", 0, true));
        fake.run();
        check(fake.removed.equals(Arrays.asList(other)) && fake.dynamic().equals(Arrays.asList("1")),
                "another account's shortcut goes");
        check(ShortcutSync.thread(other, "100") == null, "and names no chat of this one");
        fake.unreadable = true;
        fake.system.put(other, new ShortcutSync.Held(other, "name1", 0, false));
        fake.run();
        check(!fake.system.containsKey(other), "even with the inbox unreadable");
    }

    private static void removal() {
        Fake fake = new Fake().chats("1", "2", "3");
        fake.run();
        fake.closed.add("2");
        fake.run();
        check(fake.removed.equals(Arrays.asList(id("2"))), "blocked or left");
        check(fake.dynamic().equals(Arrays.asList("1", "3")), "and not published again");
        // Deleted, spam or a request: gone from the list and not writable.
        fake.closed.add("3");
        fake.chats("1").run();
        check(!fake.system.containsKey(id("3")), "deleted");
        fake.closed.add("1");
        fake.chats().run();
        check(fake.system.isEmpty(), "the last one");
    }

    private static void ids() {
        check("5".equals(ShortcutSync.thread(id("5"), "100")), "round trip");
        for (String bad : new String[]{null, "", "chat.100.", "chat.100.5x", "chat.1000.5", "chat.100.-5", "5"})
            check(ShortcutSync.thread(bad, "100") == null, "refused");
        check(ShortcutSync.thread(id("5"), null) == null, "no account");
    }

    private static void gate() {
        ShortcutSync.Gate gate = new ShortcutSync.Gate();
        check(gate.due("a", 1000), "first");
        check(!gate.due("a", 2000), "nothing moved");
        check(gate.due("b", 3000), "moved");
        check(gate.due("b", 3000 + ShortcutSync.RECHECK_MS), "later");
        gate.reset();
        check(gate.due("b", 3001 + ShortcutSync.RECHECK_MS), "after a reset");
    }
}
