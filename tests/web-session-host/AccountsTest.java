package org.messengpui.nativeapp;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;

/** The list of accounts, their slots, and how the carousel turns. Made-up accounts; no Android runtime. */
public final class AccountsTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static NativeSessionStore store(Path root, int slot, Map<String, SecretKey> keys) {
        return new NativeSessionStore(root.resolve("web-" + slot), "test/" + slot,
                NativeSessionStore.prefix(slot, NativeSessionStore.WEB_KEY_PREFIX), new NativeSessionStore.Keys() {
            public SecretKey create(String alias) throws Exception {
                KeyGenerator generator = KeyGenerator.getInstance("AES");
                generator.init(256);
                keys.put(alias, generator.generateKey());
                return keys.get(alias);
            }
            public SecretKey get(String alias) { return keys.get(alias); }
            public List<String> aliases() { return new ArrayList<>(keys.keySet()); }
            public void delete(String alias) { keys.remove(alias); }
        }, new NativeSessionStore.Publication() {
            public void replace(Path from, Path to) throws Exception { Files.move(from, to, StandardCopyOption.REPLACE_EXISTING); }
            public void syncDirectory(Path directory) { }
        });
    }

    private static String login(NativeSessionStore store) throws Exception {
        try (NativeSessionStore.Candidate saved = store.readCandidate()) {
            return saved == null ? null : saved.accountId() + ":" + new String(saved.takeBytes(), StandardCharsets.UTF_8);
        }
    }

    public static void main(String[] arguments) throws Exception {
        Path root = Files.createTempDirectory("messengpui-accounts-");
        File dir = root.toFile();
        try {
            slots(dir);
            stores(root);
        } finally {
            try (java.util.stream.Stream<Path> all = Files.walk(root)) {
                all.sorted(java.util.Comparator.reverseOrder()).forEach(path -> path.toFile().delete());
            }
        }
        carousel();
        System.out.println("AccountsTest: " + checks + " checks passed");
    }

    private static void slots(File dir) {
        Accounts none = Accounts.read(dir);
        check(none.open == 0 && none.all.isEmpty() && none.slotFor("11") == 0, "the login of an earlier version is the first slot");
        Accounts.add(dir, "11", 0, false);
        Accounts.named(dir, "11", " Robin\tHale\n");
        Accounts one = Accounts.read(dir);
        check(one.all.size() == 1 && one.of("11").name.equals("Robin Hale"), "a name of one line");
        check(one.slotFor("11") == 0 && one.slotFor("22") == 1, "a new account has a slot of its own");
        Accounts.add(dir, "22", 1, false);
        check(Accounts.read(dir).open == 0, "added during a call, not opened");
        Accounts.add(dir, "22", 1, true);
        Accounts two = Accounts.read(dir);
        check(two.open == 1 && two.all.size() == 2 && two.slotOf("11") == 0 && two.slotOf("22") == 1, "opened");
        check(two.slotOf("99") == 1, "an unknown one is the open one");
        check(!Accounts.open(dir, "99") && Accounts.open(dir, "11") && Accounts.read(dir).open == 0, "only those that are here open");
        Accounts.named(dir, "22", "");
        Accounts.named(dir, "99", "Nobody");
        check(Accounts.read(dir).of("22").name.isEmpty() && Accounts.read(dir).of("99") == null, "no name for nobody");
        File blocked = new File(dir, "accounts-v1.part");
        check(blocked.mkdir(), "nothing can be written");
        boolean refused = false;
        try { Accounts.forget(dir, "11"); } catch (IllegalStateException expected) { refused = true; }
        check(refused && Accounts.read(dir).of("11") != null, "said, and still in the list");
        blocked.delete();
        check("22".equals(Accounts.forget(dir, "11")) && Accounts.read(dir).open == 1, "the other one is next");
        check(Accounts.read(dir).slotFor("33") == 2 && Accounts.read(dir).slotFor("11") == 2, "a slot is not given out again");
        Accounts.add(dir, "33", 2, false);
        check("22".equals(Accounts.forget(dir, "33")), "the open one stays open");
        check(Accounts.forget(dir, "22") == null, "nobody is left");
        Accounts empty = Accounts.read(dir);
        check(empty.all.isEmpty() && empty.open == 3 && empty.slotFor("11") == 3, "and the next login starts afresh");
    }

    /** All slots share the phone's one store of keys, and none may touch another's. */
    private static void stores(Path root) throws Exception {
        Map<String, SecretKey> keys = new HashMap<>();
        List<NativeSessionStore> stores = new ArrayList<>();
        for (int slot : Arrays.asList(0, 1, 11)) stores.add(store(root, slot, keys));
        for (int i = 0; i < 3; i++) stores.get(i).saveCandidate("1" + i, ("first" + i).getBytes(StandardCharsets.UTF_8));
        for (int i = 0; i < 3; i++) stores.get(i).saveCandidate("1" + i, ("again" + i).getBytes(StandardCharsets.UTF_8));
        for (int i = 0; i < 3; i++) check(("1" + i + ":again" + i).equals(login(stores.get(i))), "each keeps its login " + i);
        check(keys.size() == 3, "one key each");
        stores.get(1).clear("11");
        check(login(stores.get(1)) == null && "10:again0".equals(login(stores.get(0))) && "12:again2".equals(login(stores.get(2))),
                "logging out one leaves the others");
    }

    private static void carousel() {
        check(CarouselMath.scale(0) == 1 && CarouselMath.scale(1) == CarouselMath.SIDE && CarouselMath.scale(-3) == CarouselMath.SIDE, "the middle one is large");
        check(CarouselMath.alpha(0, false) == 1 && CarouselMath.alpha(2, false) == 0 && CarouselMath.alpha(1, true) < CarouselMath.alpha(1, false), "seen");
        check(CarouselMath.nameAlpha(1) == 1 && CarouselMath.nameAlpha(0.5f) == 0, "the name goes before the next comes");
        check(CarouselMath.dragged(0, 0.6f, 2, false) == 0.6f && CarouselMath.dragged(0, -1, 2, false) == -0.25f
                && CarouselMath.dragged(2, 1, 2, false) == 2.25f, "it pulls back past its ends");
        check(CarouselMath.rest(0, 0.6f, 0, 2, false) == 1 && CarouselMath.rest(0, 0.4f, 0, 2, false) == 0, "the nearest");
        check(CarouselMath.rest(0, 0.2f, 900, 2, false) == 1 && CarouselMath.rest(1, 0.9f, -900, 2, false) == 0, "a flick");
        check(CarouselMath.rest(0, -0.2f, -900, 2, false) == 0 && CarouselMath.rest(2, 2.2f, 900, 2, false) == 2, "not past its ends");
        check(CarouselMath.rest(0, 1.9f, 0, 2, false) == 1, "one at a time");
        float held = CarouselMath.dragged(0, 0.8f, 2, true);
        check(held < 0.3f && CarouselMath.rest(0, held, 0, 2, true) == 1, "in a call it hardly moves, and still knows what was meant");
    }
}
