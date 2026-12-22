package org.messengpui.nativeapp;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.List;

/** Paging and withdrawals of the shared media lists, file names, and what a gallery save leaves behind. */
public final class SharedMediaTest {
    private static int checks;
    private static void check(boolean value) {
        if (!value) throw new AssertionError("shared media check " + (checks + 1));
        ++checks;
    }

    private static SharedMedia.Entry entry(String id, String url) {
        return new SharedMedia.Entry(new NativeInbox.Message(id, "t", "8", "", 1, NativeInbox.KIND_IMAGE), url, null, 0);
    }

    private static List<SharedMedia.Entry> entries(String prefix, int count) {
        List<SharedMedia.Entry> list = new ArrayList<>();
        for (int i = 0; i < count; i++) list.add(entry(prefix + i, null));
        return list;
    }

    private static String ids(SharedMedia.Tab tab) {
        StringBuilder out = new StringBuilder();
        for (SharedMedia.Entry e : tab.entries) {
            if (out.length() > 0) out.append(' ');
            out.append(e.row.id);
            if (e.url != null) out.append('=').append(e.url);
        }
        return out.toString();
    }

    private static void paging() {
        SharedMedia.Tab tab = new SharedMedia.Tab();
        check(tab.wantsPage(-1) && !tab.complete());
        tab.loading = true;
        check(!tab.wantsPage(-1));
        // A short, or empty, page with a cursor is read past at once.
        tab.loaded(new ArrayList<>(), "a");
        check(tab.wantsPage(-1) && "a".equals(tab.cursor()) && !tab.complete());
        tab.loaded(entries("m", 60), "b");
        check(!tab.wantsPage(-1) && !tab.wantsPage(20));
        check(tab.wantsPage(60 - SharedMedia.AHEAD));
        // A row met twice is listed once.
        tab.loaded(entries("m", 62), null);
        check(tab.entries.size() == 62 && tab.complete() && !tab.wantsPage(61));
        tab.failed();
        check(tab.failed && !tab.wantsPage(61));
    }

    private static void withdrawals() {
        SharedMedia.Tab tab = new SharedMedia.Tab();
        List<SharedMedia.Entry> first = new ArrayList<>();
        first.add(entry("a", "one"));
        first.add(entry("a", "two"));
        first.add(entry("b", "three"));
        first.add(entry("c", "four"));
        tab.loaded(first, "next");
        check(tab.checks().size() == 1 && tab.checks().get(0).length == 3);
        List<SharedMedia.Entry> same = new ArrayList<>(first);
        check(!tab.keep(tab.checks().get(0), same) && ids(tab).equals("a=one a=two b=three c=four"));
        // "b" was unsent, and an edit changed the links of "a".
        List<SharedMedia.Entry> now = new ArrayList<>();
        now.add(entry("a", "five"));
        now.add(entry("c", "four"));
        check(tab.keep(new String[] {"a", "b", "c"}, now));
        check(ids(tab).equals("a=five c=four"));
        // Rows outside the group that was read again stay.
        check(tab.keep(new String[] {"c"}, new ArrayList<>()));
        check(ids(tab).equals("a=five"));
        // A withdrawn row can be listed again if a later page brings it back.
        tab.loaded(java.util.Collections.singletonList(entry("b", "three")), null);
        check(ids(tab).equals("a=five b=three"));
        SharedMedia.Tab large = new SharedMedia.Tab();
        large.loaded(entries("x", SharedMedia.CHECK * 2 + 1), null);
        List<String[]> groups = large.checks();
        check(groups.size() == 3 && groups.get(0).length == SharedMedia.CHECK && groups.get(2).length == 1);
    }

    private static void names() {
        check(SharedMedia.fileName(NativeInbox.KIND_DOCUMENT, "../plan.pdf", true, null, 1).equals("plan.pdf"));
        // A plain chat's words are a caption, never a name.
        check(SharedMedia.fileName(NativeInbox.KIND_DOCUMENT, "private words", false, null, 1).equals("📄 File"));
        check(SharedMedia.fileName(NativeInbox.KIND_DOCUMENT, "private words", false, "a/b.txt", 3)
                .equals("ab.txt and 2 more"));
        check(SharedMedia.fileName(NativeInbox.KIND_VOICE, "words", true, null, 0).equals("🎤 Voice message"));
        AttachmentExport photo = AttachmentExport.of("Photo.jpg", "image/jpeg");
        check(photo.galleryName(0, java.util.TimeZone.getTimeZone("UTC")).equals("Photo 19700101-000000-000.jpg"));
        check(!photo.galleryName(1, java.util.TimeZone.getTimeZone("UTC"))
                .equals(photo.galleryName(2, java.util.TimeZone.getTimeZone("UTC"))));
    }

    /** Records what a save did with its gallery entry, failing at one step. */
    private static final class Fake implements ViewerActions.Entry {
        final String failAt;
        final ByteArrayOutputStream written = new ByteArrayOutputStream();
        boolean published, discarded;
        Fake(String failAt) { this.failAt = failAt; }
        private void step(String name) throws IOException { if (name.equals(failAt)) throw new IOException(name); }
        @Override public OutputStream open() throws IOException {
            step("open");
            if ("null".equals(failAt)) return null;
            return new OutputStream() {
                @Override public void write(int b) throws IOException {
                    step("write");
                    written.write(b);
                }
                @Override public void close() throws IOException { step("close"); }
            };
        }
        @Override public void publish() throws IOException { step("publish"); published = true; }
        @Override public void discard() { discarded = true; }
    }

    private static void gallery() {
        byte[] data = {1, 2, 3};
        Fake good = new Fake("");
        check(ViewerActions.write(good, data) && good.published && !good.discarded && good.written.size() == 3);
        for (String step : new String[] {"open", "null", "write", "close", "publish"}) {
            Fake failed = new Fake(step);
            check(!ViewerActions.write(failed, data));
            check(failed.discarded && !failed.published);
        }
        check(ViewerActions.galleryAllowed(29, NativeInbox.KIND_IMAGE, "image/jpeg"));
        check(ViewerActions.galleryAllowed(34, NativeInbox.KIND_VIDEO, "video/mp4"));
        check(!ViewerActions.galleryAllowed(28, NativeInbox.KIND_IMAGE, "image/jpeg"));
        check(!ViewerActions.galleryAllowed(34, NativeInbox.KIND_STICKER, "image/webp"));
        check(!ViewerActions.galleryAllowed(34, NativeInbox.KIND_DOCUMENT, "image/png"));
        check(!ViewerActions.galleryAllowed(34, NativeInbox.KIND_VIDEO, "application/octet-stream"));
    }

    public static void main(String[] args) {
        paging();
        withdrawals();
        names();
        gallery();
        System.out.println("PASS shared media (" + checks + " checks)");
    }
}
