package org.messengpui.nativeapp;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/**
 * The accounts this phone is logged in to, and which of them is open. The login and the keys of each lie in a slot
 * of their own, see {@link NativeSessionStore}; here is only which slot is whose. So opening another account changes
 * one number, and no secret is ever moved. Read from the file each time, since calls run in a process of their own.
 * No Android classes, host-tested.
 */
final class Accounts {
    static final class Account {
        final int slot;
        final String id, name;
        Account(int slot, String id, String name) { this.slot = slot; this.id = id; this.name = name; }
    }

    private static final Object LOCK = new Object();
    private static final int MOST_BYTES = 64 * 1024;

    /** The slot that is open. The first one is where the login of earlier versions lies. */
    final int open;
    /** In the order they were added. */
    final List<Account> all;
    /** A slot is never given out twice, so what was left in one can never be taken for another account's. */
    private final int next;

    private Accounts(int open, int next, List<Account> all) {
        this.open = open;
        this.next = next;
        this.all = Collections.unmodifiableList(all);
    }

    static Accounts read(File directory) {
        synchronized (LOCK) {
            File file = file(directory);
            int open = 0, next = 1;
            List<Account> all = new ArrayList<>();
            try {
                if (!file.isFile() || file.length() > MOST_BYTES) return new Accounts(0, 1, all);
                String[] lines = new String(Files.readAllBytes(file.toPath()), StandardCharsets.UTF_8).split("\n");
                String[] head = lines[0].split("\t");
                open = Integer.parseInt(head[0]);
                next = Integer.parseInt(head[1]);
                for (int i = 1; i < lines.length; i++) {
                    String[] parts = lines[i].split("\t", 3);
                    all.add(new Account(Integer.parseInt(parts[0]), parts[1], parts.length > 2 ? parts[2] : ""));
                }
            } catch (IOException | RuntimeException unreadable) {
                // It is replaced whole or not at all, so this does not happen. The slots are still there to be read.
            }
            return new Accounts(open, next, all);
        }
    }

    Account of(String id) {
        for (Account one : all) if (one.id.equals(id)) return one;
        return null;
    }

    /** Where what belongs to this account lies. One that is not in the list yet is the open one. */
    int slotOf(String id) {
        Account known = of(id);
        return known == null ? open : known.slot;
    }

    /** Where the login of this account is to go. */
    int slotFor(String id) {
        Account known = of(id);
        return known != null ? known.slot : all.isEmpty() ? open : next;
    }

    /** This account is logged in, with its login in {@code slot}. {@code opens} makes it the open one. */
    static void add(File directory, String id, int slot, boolean opens) {
        synchronized (LOCK) {
            Accounts now = read(directory);
            List<Account> all = new ArrayList<>(now.all);
            Account known = now.of(id);
            if (known != null && known.slot == slot && (!opens || now.open == slot)) return;
            if (known == null) all.add(new Account(slot, id, ""));
            else all.set(all.indexOf(known), new Account(slot, id, known.name));
            write(directory, opens ? slot : now.open, Math.max(now.next, slot + 1), all);
        }
    }

    /** Opens this account from now on. False when it is not here. */
    static boolean open(File directory, String id) {
        synchronized (LOCK) {
            Accounts now = read(directory);
            Account known = now.of(id);
            return known != null && (now.open == known.slot || write(directory, known.slot, now.next, now.all));
        }
    }

    static void named(File directory, String id, String name) {
        synchronized (LOCK) {
            Accounts now = read(directory);
            Account known = now.of(id);
            String clean = name == null ? "" : name.replaceAll("[\\t\\r\\n]+", " ").trim();
            if (known == null || clean.isEmpty() || clean.equals(known.name)) return;
            List<Account> all = new ArrayList<>(now.all);
            all.set(all.indexOf(known), new Account(known.slot, id, clean));
            write(directory, now.open, now.next, all);
        }
    }

    /**
     * The account logged out. Gives the one that is open now, or null when none is left. Throws when that could not
     * be written: the account is still in the list then, to be logged out again.
     */
    static String forget(File directory, String id) {
        synchronized (LOCK) {
            Accounts now = read(directory);
            Account known = now.of(id);
            List<Account> all = new ArrayList<>(now.all);
            if (known != null) all.remove(known);
            if (all.isEmpty()) {
                // The next login goes to a slot nobody had.
                if (!write(directory, now.next, now.next + 1, all)) throw new IllegalStateException("accounts not written");
                return null;
            }
            Account first = all.get(0);
            for (Account one : all) if (one.slot == now.open) first = one;
            if (!write(directory, first.slot, now.next, all)) throw new IllegalStateException("accounts not written");
            return first.id;
        }
    }

    private static File file(File directory) { return new File(directory, "accounts-v1"); }

    private static boolean write(File directory, int open, int next, List<Account> all) {
        StringBuilder text = new StringBuilder().append(open).append('\t').append(next).append('\n');
        for (Account one : all) text.append(one.slot).append('\t').append(one.id).append('\t').append(one.name).append('\n');
        File to = file(directory), part = new File(directory, "accounts-v1.part");
        try {
            try (FileOutputStream out = new FileOutputStream(part)) {
                out.write(text.toString().getBytes(StandardCharsets.UTF_8));
                out.getFD().sync();
            }
            Files.move(part.toPath(), to.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
            return true;
        } catch (IOException failed) {
            part.delete();
            return false;
        }
    }
}
