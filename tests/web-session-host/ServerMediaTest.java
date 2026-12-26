package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;

/**
 * The server part of the shared media screen: it asks only for a first opening, a scroll or a tap, its entries
 * join the saved ones, and what is not saved stays out of the saved lists' checks. Synthetic values only.
 */
public final class ServerMediaTest {
    private static int checks;
    private static void check(boolean value) {
        if (!value) throw new AssertionError("server media check " + (checks + 1));
        ++checks;
    }

    private static final class Session implements ServerMedia.Port {
        long handle = 5, visit = 40;
        final List<String> calls = new ArrayList<>();
        final String[][] results = {idle(), idle(), idle()};
        boolean refuse;

        public long handle() { return handle; }
        public long open(long session, String thread) {
            calls.add("open " + session + " " + thread);
            return visit == 0 ? 0 : ++visit;
        }
        public boolean more(long session, long number, int list) {
            calls.add("more " + number + " " + list);
            if (!refuse) results[list] = answer("pending", "1", "0", "");
            return !refuse;
        }
        public String[] result(long session, long number, int list) { return results[list]; }
        public void close(long session, long number) { calls.add("close " + number); }

        String asked() {
            String all = String.join(", ", calls);
            calls.clear();
            return all;
        }
    }

    private static String[] idle() { return answer("idle", "1", "0", ""); }

    private static String[] answer(String state, String more, String answers, String report, String... entries) {
        List<String> all = new ArrayList<>(Arrays.asList(state, more, answers, report));
        all.addAll(Arrays.asList(entries));
        return all.toArray(new String[0]);
    }

    private static String[] join(String[]... parts) {
        List<String> all = new ArrayList<>();
        for (String[] part : parts) all.addAll(Arrays.asList(part));
        return all.toArray(new String[0]);
    }

    private static String[] item(String id, long at, int kind, boolean saved, String name, String url) {
        return new String[] {id, Long.toString(at), Integer.toString(kind), saved ? "1" : "0", name, url};
    }

    private static String[] photo(String id, long at) { return item(id, at, NativeInbox.KIND_IMAGE, false, "", ""); }

    private static String ids(List<SharedMedia.Entry> entries) {
        StringBuilder out = new StringBuilder();
        for (SharedMedia.Entry entry : entries) {
            if (out.length() > 0) out.append(' ');
            out.append(entry.row.id);
        }
        return out.toString();
    }

    private static SharedMedia.Entry saved(String id, long at) {
        return new SharedMedia.Entry(new NativeInbox.Message(id, "42", "8", "", at, NativeInbox.KIND_IMAGE),
                null, null, 0);
    }

    private static void asking() {
        Session session = new Session();
        ServerMedia server = new ServerMedia("42", session);
        // Opening the screen is not enough: the saved part must be listed and the view be at its end.
        check(!server.want(0, true, true));
        server.opened(0);
        check(!server.want(0, false, true) && !server.want(0, true, false) && session.calls.isEmpty());
        check(!server.offersMore(0) && !server.ended(0) && !server.loading(0));
        check(server.want(0, true, true));
        check("open 5 42, more 41 0".equals(session.asked()) && server.loading(0) && !server.offersMore(0));

        // One request at a time. The list on screen goes first, and the other asks again when it is back.
        check(!server.want(0, true, true) && session.calls.isEmpty());
        server.opened(1);
        check(server.want(1, true, true) && "more 41 1".equals(session.asked()));
        check(server.loading(1) && !server.loading(0));
        server.opened(0);
        check(server.want(0, true, true) && "more 41 0".equals(session.asked()));
        check(!server.poll() && server.loading(0));
        session.results[0] = answer("done", "1", "1", "group=0 rows=1", photo("mid.a", 50));
        check(server.poll() && !server.loading(0));
        check("mid.a".equals(ids(server.entries(0))) && server.entries(0).get(0).row.unsaved);
        check("group=0 rows=1".equals(server.takeReport()) && server.takeReport() == null);

        // Never by itself, however near the end the view is.
        check(!server.want(0, true, true) && session.calls.isEmpty() && server.offersMore(0));
        // Nor for opening the list again.
        server.opened(0);
        check(!server.want(0, true, true) && session.calls.isEmpty());
        // The list opened while the other request was open asks now.
        check(server.want(1, true, true) && "more 41 1".equals(session.asked()));
        session.results[1] = answer("done", "0", "1", "group=1 rows=0");
        check(server.poll() && server.ended(1) && !server.offersMore(1) && server.entries(1).isEmpty());
        server.scrolled(1);
        check(!server.want(1, true, true) && session.calls.isEmpty());

        // A scroll asks for the next page.
        server.scrolled(0);
        check(!server.want(0, true, false) && server.want(0, true, true));
        check("more 41 0".equals(session.asked()));
    }

    private static void failures() {
        Session session = new Session();
        ServerMedia server = new ServerMedia("42", session);
        server.opened(0);
        check(server.want(0, true, true));
        session.asked();
        session.results[0] = answer("failed", "1", "0", "");
        check(server.poll() && server.failed(0) && !server.offersMore(0) && !server.ended(0));
        // A scroll does not try again; only a tap does.
        server.scrolled(0);
        check(!server.want(0, true, true) && session.calls.isEmpty());
        server.tapped(0);
        check(!server.failed(0) && server.want(0, true, true) && "more 41 0".equals(session.asked()));

        // Not online: said so, and nothing is opened.
        Session offline = new Session();
        offline.handle = 0;
        ServerMedia waiting = new ServerMedia("42", offline);
        waiting.opened(0);
        check(waiting.want(0, true, true) && waiting.failed(0) && offline.calls.isEmpty());
        offline.handle = 7;
        waiting.tapped(0);
        check(waiting.want(0, true, true) && "open 7 42, more 41 0".equals(offline.asked()));

        // A visit that could not be opened, or a request that was not taken.
        Session closed = new Session();
        closed.visit = 0;
        ServerMedia none = new ServerMedia("42", closed);
        none.opened(0);
        check(none.want(0, true, true) && none.failed(0) && "open 5 42".equals(closed.asked()));
        closed.visit = 40;
        closed.refuse = true;
        none.tapped(0);
        check(none.want(0, true, true) && none.failed(0) && !none.loading(0));

        // A chat the server is not asked about.
        Session encrypted = new Session();
        ServerMedia off = new ServerMedia("43", encrypted);
        off.off();
        off.opened(0);
        off.tapped(0);
        check(!off.want(0, true, true) && encrypted.calls.isEmpty() && !off.failed(0) && !off.offersMore(0));
        Session other = new Session();
        ServerMedia unsupported = new ServerMedia("43", other);
        unsupported.opened(0);
        check(unsupported.want(0, true, true));
        other.results[0] = answer("unsupported", "0", "0", "");
        check(unsupported.poll() && !unsupported.failed(0) && !unsupported.ended(0) && !unsupported.offersMore(0));
        unsupported.opened(1);
        check(!unsupported.want(1, true, true));
    }

    private static void entries() {
        Session session = new Session();
        ServerMedia server = new ServerMedia("42", session);
        server.opened(1);
        check(server.want(1, true, true));
        session.results[0] = answer("idle", "1", "0", "", join(photo("mid.p", 20), photo("mid.q", 60)));
        session.results[1] = answer("done", "1", "1", "r", join(
                item("mid.f", 30, NativeInbox.KIND_DOCUMENT, true, "synthetic.pdf", ""),
                item("mid.g", 40, NativeInbox.KIND_AUDIO, false, "", "")));
        session.results[2] = answer("idle", "1", "0", "", join(
                item("mid.l", 10, NativeInbox.KIND_TEXT, false, "", "https://example.org/a"),
                item("mid.empty", 11, NativeInbox.KIND_TEXT, false, "", "")));
        check(server.poll());
        check("mid.q mid.p".equals(ids(server.entries(0))));
        check("mid.g mid.f".equals(ids(server.entries(1))));
        check("synthetic.pdf".equals(server.entries(1).get(1).name) && !server.entries(1).get(1).row.unsaved);
        check("🎵 Audio".equals(server.entries(1).get(0).name));
        check("mid.l".equals(ids(server.entries(2))) && "https://example.org/a".equals(server.entries(2).get(0).url));

        // Merged by time, and a message the saved list shows is not listed twice.
        List<SharedMedia.Entry> mine = Arrays.asList(saved("mid.s1", 70), saved("mid.q", 60), saved("mid.s2", 10));
        check("mid.s1 mid.q mid.p mid.s2".equals(ids(ServerMedia.merge(mine, server.entries(0)))));
        check("mid.q mid.p".equals(ids(ServerMedia.merge(new ArrayList<>(), server.entries(0)))));
        check("mid.s1 mid.q mid.s2".equals(ids(ServerMedia.merge(mine, new ArrayList<>()))));

        // What the session no longer holds leaves; an unchanged read moves nothing.
        check(!server.refresh());
        session.results[0] = answer("idle", "1", "0", "", photo("mid.p", 20));
        check(server.refresh() && "mid.p".equals(ids(server.entries(0))));

        // Another session knows nothing of these, and no session nothing either.
        session.handle = 6;
        check(server.refresh() && server.entries(0).isEmpty() && server.entries(1).isEmpty());
        check(!server.refresh() && !server.offersMore(1));
        session.asked();
        server.scrolled(1);
        check(server.want(1, true, true) && "open 6 42, more 42 1".equals(session.asked()));
        session.results[1] = answer("done", "1", "1", "r", photo("mid.n", 5));
        check(server.poll() && "mid.n".equals(ids(server.entries(1))));
        session.handle = 0;
        check(server.poll() && server.entries(1).isEmpty());

        session.handle = 6;
        server.scrolled(1);
        check(server.want(1, true, true));
        session.asked();
        server.close();
        check("close 43".equals(session.asked()) && server.entries(1).isEmpty());
        server.close();
        check(session.calls.isEmpty());
    }

    private static NativeInbox.Message row(String id, long at, boolean unsaved) {
        NativeInbox.Message row = new NativeInbox.Message(id, "42", "", "", at, NativeInbox.KIND_IMAGE);
        row.unsaved = unsaved;
        return row;
    }

    private static void viewer() {
        NativeInbox.Message a = row("mid.a", 30, false), b = row("mid.b", 20, true), c = row("mid.c", 10, false);
        NativeInbox.Message doc = new NativeInbox.Message("mid.d", "42", "", "", 5, NativeInbox.KIND_DOCUMENT);
        NativeWebSession.Part part = new NativeWebSession.Part(1, NativeInbox.KIND_IMAGE, null);
        MediaAlbum album = MediaAlbum.among(Arrays.asList(a, b, c, doc), b, Collections.singletonList(part), 5, 0);
        // The whole list, the chosen one in its place, and nothing older to read.
        check(album.size() == 3 && album.index() == 1 && album.current().row == b);
        check(album.peek(-1).row == a && album.peek(1).row == c && !album.wantsPage());
        // Only the saved rows are looked up in the saved lists.
        List<MediaAlbum.Check> saved = album.checks();
        check(saved.size() == 1 && Arrays.asList(saved.get(0).ids).equals(Arrays.asList("mid.a", "mid.c")));
        check(album.elsewhere().size() == 1 && album.elsewhere().get(0) == b);
        check(album.keep(new MediaAlbum.Check(SharedMedia.MEDIA, new String[] {"mid.b"}), Collections.emptySet())
                == MediaAlbum.Outcome.MOVED && album.elsewhere() == null && album.size() == 2);

        // A sender the server did not name may be you: such a picture is not saved to the gallery by itself.
        check(PhotoSaver.wanted(0, "1", a) == true);
        check(PhotoSaver.wanted(0, "1", b) == false);
        check(a.with(null, NativeInbox.Activity.EMPTY).unsaved == false && b.with(null, NativeInbox.Activity.EMPTY).unsaved);
    }

    public static void main(String[] args) {
        asking();
        failures();
        entries();
        viewer();
        System.out.println("Server media checks passed (" + checks + " assertions)");
    }
}
