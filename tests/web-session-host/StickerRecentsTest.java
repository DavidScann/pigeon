package org.messengpui.nativeapp;

import java.util.HashMap;
import java.util.List;
import java.util.Map;

public final class StickerRecentsTest {
    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    /** Stands in for the per-account SharedPreferences files. */
    private static final class Files {
        final Map<String,String> content = new HashMap<>();
        StickerRecents open(String account) {
            String name = StickerRecents.preferencesName(account);
            return new StickerRecents(new StickerRecents.Store() {
                public String read() { return content.get(name); }
                public void write(String value) { content.put(name, value); }
            });
        }
    }

    private static String ids(List<StickerRecents.Entry> list) {
        StringBuilder out = new StringBuilder();
        for (StickerRecents.Entry e : list) out.append(e.id).append(' ');
        return out.toString().trim();
    }

    public static void main(String[] args) {
        files();
        Files files = new Files();
        StickerRecents recents = files.open("a");
        check(recents.list().isEmpty(), "starts empty");

        // Newest first by message time, whatever order they were seen in.
        check(recents.record("t1", "m2", 200) && recents.record("t1", "m1", 100) && recents.record("t2", "m3", 300), "recorded");
        check(ids(recents.list()).equals("m3 m2 m1"), "ordered by time, not by arrival: " + ids(recents.list()));

        // The same sticker twice keeps one place; a newer time moves it up, an older one is ignored.
        check(!recents.record("t1", "m1", 100) && !recents.record("t1", "m1", 50), "same or older time changes nothing");
        check(recents.record("t1", "m1", 400) && ids(recents.list()).equals("m1 m3 m2"), "newer time moves it to the front");
        check(recents.record("t2", "m2", 150) && recents.list().size() == 4, "same id in another thread is another sticker");

        // The cap keeps the newest 24.
        recents = files.open("cap");
        for (int i = 0; i < 40; i++) recents.record("t", "s" + i, 1000 + i);
        List<StickerRecents.Entry> all = recents.list();
        check(all.size() == StickerRecents.CAP && all.get(0).id.equals("s39") && all.get(23).id.equals("s16"), "cap of 24, newest kept");
        check(!recents.record("t", "old", 5) && recents.list().size() == 24, "older than a full list is not added");
        check(recents.record("t", "mid", 1020) && recents.list().size() == 24 && !ids(recents.list()).contains("s16"), "a newer one pushes the oldest out");

        // It is saved and read back identically by a fresh object, and bad input is refused.
        check(ids(files.open("cap").list()).equals(ids(recents.list())), "survives a restart");
        check(!recents.record(null, "x", 1) && !recents.record("t", "", 1) && !recents.record("t", "a\tb", 1)
                && !recents.record("t", "a\nb", 1) && !recents.record("t", "x", -1), "unusable references are refused");
        check(!recents.record("t", new String(new char[300]).replace('\0', 'x'), 1), "overlong id refused");

        // Accounts are isolated, and clearing one leaves the other alone.
        StickerRecents b = files.open("b");
        check(b.list().isEmpty(), "another account starts empty");
        b.record("tb", "mb", 1);
        check(ids(files.open("a").list()).contains("m1") && !ids(files.open("a").list()).contains("mb"), "account a unaffected");
        check(!StickerRecents.preferencesName("a").equals(StickerRecents.preferencesName("b")) && StickerRecents.preferencesName(null) == null
                && StickerRecents.preferencesName("") == null, "one file per account");
        files.open("a").clear();
        check(files.open("a").list().isEmpty() && ids(files.open("b").list()).equals("mb"), "clear is per account");

        // Damaged stored text never throws and never exceeds the cap.
        StickerRecents damaged = new StickerRecents(new StickerRecents.Store() {
            public String read() { return "x\ty\nonly-one-field\nt\tm\tnot-a-number\nt\tok\t7\nt\tok\t9\n\t\t\n"; }
            public void write(String value) { }
        });
        check(ids(damaged.list()).equals("ok"), "bad lines dropped, duplicates collapsed: " + ids(damaged.list()));
        StringBuilder many = new StringBuilder();
        for (int i = 0; i < 100; i++) many.append(i == 0 ? "" : "\n").append("t\tm").append(i).append('\t').append(i);
        check(StickerRecents.parse(many.toString()).size() == StickerRecents.CAP, "parse re-applies the cap");

        StickerRecents pins = files.open("pins");
        StickerRecents.Entry one = new StickerRecents.Entry("1","first",1);
        StickerRecents.Entry copy = new StickerRecents.Entry("1","again",2);
        StickerRecents.Entry hidden = new StickerRecents.Entry("2","sealed",3,true);
        StickerRecents.Entry last = new StickerRecents.Entry("3","last",4);
        Map<StickerRecents.Entry,Long> eligible=new java.util.LinkedHashMap<>();
        eligible.put(one,12L); eligible.put(hidden,99L); eligible.put(last,77L); eligible.put(copy,12L);
        pins.record("1","first",200);
        pins.record("2","sealed",300);
        pins.record("3","last",400);
        check(ids(pins.tab(eligible,false)).equals("last again"), "deduplicate plain catalog items and reject encrypted seeds");
        check(ids(pins.tab(eligible,true)).equals("last first"),"favorites use a live exact identity");
        check(pins.references().length==6 && pins.contains(one), "favorite ID pairs");
        check(pins.remove(one) && !pins.remove(one) && !files.open("pins").contains(one),"unpin once and persist");
        eligible.remove(last);
        check(pins.tab(eligible,true).isEmpty(),"withdrawn favorites disappear");
        eligible.put(hidden,null);
        check(ids(pins.tab(eligible,true)).equals("sealed"),"an encrypted destination can select a saved encrypted favorite");

        check(StickerTray.gridEdge(84) == 84 && StickerTray.gridEdge(420) == 192, "density cap");
        check(StickerTray.gridEdge(0) == 1 && StickerTray.gridEdge(Integer.MAX_VALUE) == 192, "valid pixel bounds");
        check(StickerTray.gridEdge(420) * StickerTray.gridEdge(420) * 4 * StickerRecents.CAP <= StickerTray.CACHE_BYTES,
                "a full tray of ARGB first frames fits the grid's byte budget");
        check(!StickerTray.validDimensions(0, 1) && !StickerTray.validDimensions(1, -1)
                && StickerTray.validDimensions(512, 512) && !StickerTray.validDimensions(32769, 100), "confirmation bounds");
        check(StickerTray.isWebp("RIFF0000WEBPmore".getBytes(java.nio.charset.StandardCharsets.US_ASCII))
                && !StickerTray.isWebp(null) && !StickerTray.isWebp(new byte[16]), "encrypted sticker signature");

        System.out.println("StickerRecentsTest passed");
    }

    private static void files() {
        try { keptFiles(); }
        catch (java.io.IOException trouble) { throw new AssertionError(trouble); }
    }

    private static void keptFiles() throws java.io.IOException {
        java.io.File cache = java.nio.file.Files.createTempDirectory("sticker-files").toFile();
        int[] asked = {0};
        java.util.function.Supplier<byte[]> ask = () -> { asked[0]++; return new byte[400]; };
        StickerFiles files = new StickerFiles(cache, 1000);
        check(files.get(7, true, ask).length == 400 && files.get(7, true, ask).length == 400 && asked[0] == 1, "asked for once");
        check(files.get(7, false, () -> null) == null && files.get(7, false, ask) != null && asked[0] == 2, "a failure is not kept");
        java.io.File dir = new java.io.File(cache, "stickers");
        for (java.io.File file : dir.listFiles()) file.setLastModified(1000);
        files.get(8, true, ask);
        files.get(9, true, ask);
        long total = 0;
        for (java.io.File file : dir.listFiles()) total += file.length();
        check(total <= 1000 && new java.io.File(dir, "9.moving").isFile(), "bounded, the oldest first: " + total);
        StickerFiles.clear(cache);
        check(!dir.exists(), "gone at Log out");
        cache.delete();
    }
}
