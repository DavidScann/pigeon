package org.messengpui.nativeapp;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.concurrent.Executor;

/**
 * The full-screen media viewer's rules: zoom and pan, page turns and drag to close, where it is among a chat's
 * photos and videos, and the life of the one full file it holds.
 */
public final class MediaViewerTest {
    private static int checks;
    private static void check(boolean value, String what) {
        if (!value) throw new AssertionError(what);
        ++checks;
    }

    private static boolean near(float a, float b) { return Math.abs(a - b) < 0.01f; }

    // ---- zoom, pan and gestures ------------------------------------------------------------------

    private static void zoom() {
        ViewerMath.Zoom zoom = new ViewerMath.Zoom();
        zoom.size(1000, 2000, 500, 500);
        check(near(zoom.drawScale(), 2) && near(zoom.left(), 0) && near(zoom.top(), 500) && !zoom.zoomed(),
                "fits the view and is centred");

        // The content under the fingers stays under them.
        float contentX = (250 - zoom.left()) / zoom.drawScale(), contentY = (900 - zoom.top()) / zoom.drawScale();
        zoom.pinch(3, 250, 900);
        check(near(zoom.scale(), 3) && zoom.zoomed(), "pinched");
        check(near(zoom.left() + contentX * zoom.drawScale(), 250), "focus stays put across");
        // 500x500 at scale 6 is 3000 tall in a 2000 view, so it can move vertically too.
        check(near(zoom.top() + contentY * zoom.drawScale(), 900), "focus stays put down");

        zoom.pinch(100, 500, 1000);
        check(near(zoom.scale(), ViewerMath.MAX_ZOOM), "scale is capped");
        zoom.pan(100_000, 100_000);
        check(near(zoom.left(), 0) && near(zoom.top(), 0), "pan stops at the near edges");
        zoom.pan(-100_000, -100_000);
        check(near(zoom.left() + 500 * zoom.drawScale(), 1000) && near(zoom.top() + 500 * zoom.drawScale(), 2000),
                "pan stops at the far edges");
        zoom.pinch(0.0001f, 0, 0);
        check(near(zoom.scale(), 1) && near(zoom.left(), 0) && near(zoom.top(), 500), "never below the fitted size");
        zoom.pan(40, 40);
        check(near(zoom.left(), 0) && near(zoom.top(), 500), "a fitted picture does not pan");

        zoom.doubleTap(100, 700);
        check(near(zoom.scale(), ViewerMath.DOUBLE_TAP_ZOOM), "double tap zooms in");
        check(near(zoom.left() + 50 * zoom.drawScale(), 100), "about the tapped point");
        zoom.doubleTap(900, 100);
        check(!zoom.zoomed() && near(zoom.left(), 0) && near(zoom.top(), 500), "and out again");

        // A narrow side stays centred while the other one pans.
        zoom.size(1000, 2000, 100, 1000);
        zoom.pinch(2, 0, 0);
        zoom.pan(500, 0);
        check(near(zoom.left(), 300), "narrow content stays centred");
        zoom.size(1000, 2000, 100, 1000);
        check(zoom.zoomed(), "the same sizes keep the zoom");
        zoom.size(2000, 1000, 100, 1000);
        check(!zoom.zoomed(), "new sizes start again");
    }

    private static void gestures() {
        check(ViewerMath.axis(5, 5, 8) == ViewerMath.UNDECIDED, "within the slop");
        check(ViewerMath.axis(-20, 5, 8) == ViewerMath.SIDEWAYS, "sideways");
        check(ViewerMath.axis(3, 20, 8) == ViewerMath.DOWN, "down");
        check(ViewerMath.axis(3, -20, 8) == ViewerMath.UNDECIDED, "up is nothing");

        float width = 900, slop = 8, fling = 1000;
        check(ViewerMath.step(301, 0, width, slop, fling, false) == ViewerMath.OLDER, "drag right for older");
        check(ViewerMath.step(-301, 0, width, slop, fling, false) == ViewerMath.NEWER, "drag left for newer");
        check(ViewerMath.step(301, 0, width, slop, fling, true) == ViewerMath.NEWER, "mirrored when right to left");
        check(ViewerMath.step(-301, 0, width, slop, fling, true) == ViewerMath.OLDER, "mirrored when right to left");
        check(ViewerMath.step(300, 0, width, slop, fling, false) == ViewerMath.STAY, "a short slow drag stays");
        check(ViewerMath.step(40, 1500, width, slop, fling, false) == ViewerMath.OLDER, "a flick turns");
        check(ViewerMath.step(400, -1500, width, slop, fling, false) == ViewerMath.STAY, "a flick back stays");
        check(ViewerMath.step(4, 5000, width, slop, fling, false) == ViewerMath.STAY, "a tap's jitter stays");
        check(ViewerMath.side(ViewerMath.OLDER, false) == -1 && ViewerMath.side(ViewerMath.NEWER, false) == 1
                && ViewerMath.side(ViewerMath.OLDER, true) == 1 && ViewerMath.side(ViewerMath.NEWER, true) == -1,
                "older waits on the left, or the right when right to left");
        check(near(ViewerMath.resist(100, true), 100) && near(ViewerMath.resist(100, false), 25), "resistance");

        check(ViewerMath.dismisses(501, 0, 2000, slop, fling), "far enough down closes");
        check(!ViewerMath.dismisses(500, 0, 2000, slop, fling), "not quite");
        check(ViewerMath.dismisses(50, 1500, 2000, slop, fling), "a downward flick closes");
        check(!ViewerMath.dismisses(900, -1500, 2000, slop, fling), "a flick back up keeps it");
        check(!ViewerMath.dismisses(-900, 0, 2000, slop, fling), "up does not close");
        check(near(ViewerMath.backdrop(0, 2000), 1) && near(ViewerMath.backdrop(1000, 2000), 0.5f)
                && near(ViewerMath.backdrop(5000, 2000), 0.2f), "the black fades");

        check(ViewerMath.decodeEdge(1080, 2400) == 1600 && ViewerMath.decodeEdge(720, 1280) == 1280
                && ViewerMath.decodeEdge(0, 0) == 1600, "decoded no larger than the screen or the old limit");
        check(Arrays.equals(ViewerMath.fit(1920, 1080, 960, 2000), new int[] {960, 540})
                && Arrays.equals(ViewerMath.fit(100, 200, 960, 2000), new int[] {960, 1920})
                && Arrays.equals(ViewerMath.fit(0, 200, 960, 2000), new int[] {1, 1}), "letterboxed");
    }

    // ---- where the viewer is ---------------------------------------------------------------------

    private static NativeInbox.Message row(String id, long time, int kind) {
        return new NativeInbox.Message(id, "t", "8", "", time, kind);
    }

    private static NativeInbox.Message photo(String id, long time) { return row(id, time, NativeInbox.KIND_IMAGE); }

    private static NativeInbox.Message[] photos(NativeInbox.Message... rows) { return rows; }

    private static NativeWebSession.Part part(long token, int kind) {
        return new NativeWebSession.Part(token, kind, "f" + token);
    }

    private static List<NativeWebSession.Part> parts(NativeWebSession.Part... parts) {
        return new ArrayList<>(Arrays.asList(parts));
    }

    private static MediaAlbum opened(NativeInbox.Message row) {
        return new MediaAlbum(row, parts(part(0, row.kind)), 1, 0);
    }

    private static String at(MediaAlbum album) {
        MediaAlbum.Item item = album.current();
        return item == null ? "" : item.row.id + (item.part == null ? "" : "/" + item.part.token);
    }

    /** Every entry, newest first, leaving the position where it was. */
    private static String all(MediaAlbum album) {
        int here = album.index();
        while (album.step(ViewerMath.NEWER)) { }
        StringBuilder out = new StringBuilder(at(album));
        while (album.step(ViewerMath.OLDER)) out.append(' ').append(at(album));
        while (album.index() > here) album.step(ViewerMath.NEWER);
        while (album.index() < here) album.step(ViewerMath.OLDER);
        return out.toString();
    }

    private static void paging() {
        MediaAlbum album = opened(photo("m5", 5));
        check(at(album).equals("m5/0") && !album.has(ViewerMath.OLDER) && !album.has(ViewerMath.NEWER)
                && !album.has(ViewerMath.STAY), "alone until the gallery is read");
        check(album.wantsPage() && album.cursor() == null, "reads from the newest end");
        album.loading = true;
        check(!album.wantsPage(), "one read at a time");
        album.loaded(photos(photo("m9", 9), photo("m8", 8)), "a");
        check(!album.loading && album.size() == 1 && album.wantsPage() && "a".equals(album.cursor()),
                "reads on until the opened message");
        album.loaded(new NativeInbox.Message[0], "b");
        check(album.size() == 1 && album.wantsPage(), "an empty page with a cursor continues");
        album.loaded(photos(photo("m7", 7), photo("m5", 5), photo("m4", 4), photo("m3", 3), photo("m2", 2),
                photo("m1", 1)), "c");
        check(all(album).equals("m9 m8 m7 m5/0 m4 m3 m2 m1") && at(album).equals("m5/0"), "both neighbours");
        check(!album.wantsPage(), "enough is left below");
        album.step(ViewerMath.OLDER);
        album.step(ViewerMath.OLDER);
        check(album.wantsPage(), "near the oldest one");
        album.loaded(photos(photo("m2", 2), photo("m0", 0)), null);
        check(album.size() == 9 && !album.wantsPage(), "listed once, and the end is the end");
        check("m3".equals(at(album)) && album.peek(ViewerMath.NEWER).row.id.equals("m4")
                && album.peek(ViewerMath.STAY) == null, "neighbours");

        // A message the gallery does not list still finds its place by time.
        MediaAlbum unlisted = opened(photo("x", 5));
        unlisted.loaded(photos(photo("m7", 7), photo("m4", 4)), "a");
        check(all(unlisted).equals("m7 x/0 m4"), "placed by time");
        MediaAlbum oldest = opened(photo("x", 1));
        oldest.loaded(photos(photo("m7", 7)), null);
        check(all(oldest).equals("m7 x/0"), "placed at the end");
    }

    private static void severalInOne() {
        NativeWebSession.Part[] choices = {part(1, NativeInbox.KIND_IMAGE), part(2, NativeInbox.KIND_DOCUMENT),
                part(3, NativeInbox.KIND_VIDEO)};
        List<NativeWebSession.Part> media = MediaAlbum.media(choices);
        check(media.size() == 2 && media.get(1).token == 3 && MediaAlbum.media(null).isEmpty(), "documents stay out");

        // Opened on the second of them: the first counts as older.
        MediaAlbum album = new MediaAlbum(photo("m5", 5), media, 1, 1);
        check(all(album).equals("m5/3 m5/1") && at(album).equals("m5/3"), "the chosen one");
        album.loaded(photos(photo("m9", 9), photo("m5", 5), photo("m2", 2)), null);
        check(all(album).equals("m9 m5/3 m5/1 m2") && at(album).equals("m5/3"), "once, between its neighbours");

        // Arriving at a message with several from the newer side lands on the last of them.
        album.step(ViewerMath.NEWER);
        check(at(album).equals("m9"), "on the neighbour");
        album.resolved(parts(part(7, 1), part(8, 1), part(9, 1)), 1, ViewerMath.STAY);
        check(all(album).equals("m9/9 m9/8 m9/7 m5/3 m5/1 m2") && at(album).equals("m9/7"), "from older: the first");
        MediaAlbum second = opened(photo("m9", 9));
        second.loaded(photos(photo("m9", 9), photo("m2", 2)), null);
        second.step(ViewerMath.OLDER);
        second.resolved(parts(part(7, 1), part(8, 1)), 1, ViewerMath.OLDER);
        check(at(second).equals("m2/8") && second.current().ordinal == 1, "from newer: the last");

        // A new session looks the same attachment up again.
        second.resolved(parts(part(17, 1), part(18, 1)), 2, ViewerMath.STAY);
        check(at(second).equals("m2/18") && second.current().session == 2 && second.size() == 3, "same place");
    }

    private static HashSet<String> present(String... ids) { return new HashSet<>(Arrays.asList(ids)); }

    private static void withdrawals() {
        MediaAlbum album = opened(photo("m3", 3));
        album.loaded(photos(photo("m5", 5), photo("m4", 4), photo("m3", 3), photo("m2", 2), photo("m1", 1)), null);
        check(album.checks().size() == 1 && album.checks().get(0).tab == SharedMedia.MEDIA
                && album.checks().get(0).ids.length == 5, "what is listed is read again");
        MediaAlbum.Check asked = album.checks().get(0);
        check(album.keep(asked, present("m1", "m2", "m3", "m4", "m5")) == MediaAlbum.Outcome.SAME, "nothing gone");
        check(album.keep(asked, present("m1", "m2", "m3", "m5")) == MediaAlbum.Outcome.SAME
                && all(album).equals("m5 m3/0 m2 m1") && at(album).equals("m3/0"), "a neighbour leaves");
        check(album.keep(asked, present("m1", "m2", "m5")) == MediaAlbum.Outcome.MOVED
                && at(album).equals("m2"), "the shown one is skipped for an older one");
        check(album.keep(album.checks().get(0), present("m5")) == MediaAlbum.Outcome.MOVED && at(album).equals("m5"),
                "or else a newer one");
        check(album.keep(album.checks().get(0), present()) == MediaAlbum.Outcome.EMPTY && album.current() == null
                && !album.wantsPage(), "nothing left closes it");

        // Before the gallery reaches the opened message.
        MediaAlbum early = opened(photo("m3", 3));
        early.loaded(photos(photo("m9", 9), photo("m8", 8)), "a");
        check(early.keep(early.checks().get(0), present("m3", "m8")) == MediaAlbum.Outcome.SAME, "a waiting row");
        early.loaded(photos(photo("m3", 3)), null);
        check(all(early).equals("m8 m3/0"), "does not come back");
        MediaAlbum alone = opened(photo("m3", 3));
        check(alone.keep(alone.checks().get(0), present()) == MediaAlbum.Outcome.EMPTY, "the opened one unsent");

        // A photo sent along with a document is listed under Files; a sticker is listed nowhere.
        MediaAlbum document = new MediaAlbum(row("d", 3, NativeInbox.KIND_DOCUMENT), parts(part(1, 1)), 1, 0);
        check(document.checks().size() == 1 && document.checks().get(0).tab == SharedMedia.FILES, "under Files");
        check(new MediaAlbum(row("s", 3, NativeInbox.KIND_STICKER), parts(part(1, 1)), 1, 0).checks().isEmpty(),
                "not listed, so not judged");

        MediaAlbum large = opened(photo("m0", 100_000));
        NativeInbox.Message[] many = new NativeInbox.Message[SharedMedia.CHECK * 2];
        for (int i = 0; i < many.length; i++) many[i] = photo("n" + i, 50_000 - i);
        large.loaded(many, null);
        check(large.checks().size() == 3 && large.checks().get(0).ids.length == SharedMedia.CHECK
                && large.checks().get(2).ids.length == 1, "read again in bounded groups");
    }

    // ---- what reaches the chat meanwhile -----------------------------------------------------------

    private static void arrivals() {
        MediaAlbum album = opened(photo("m3", 3));
        album.loaded(photos(photo("m3", 3), photo("m2", 2)), "a");
        MediaAlbum.Item shown = album.current();
        check("m3".equals(album.newest().id), "the newest listed");
        check(album.arrived(photos(photo("m5", 5), photo("m4", 4), photo("m3", 3), photo("m2", 2))) == 2,
                "two are new");
        check(all(album).equals("m5 m4 m3/0 m2") && album.current() == shown && album.index() == 2,
                "newer ones join, the same entry stays on screen");
        check(album.arrived(photos(photo("m5", 5), photo("m4", 4), photo("m3", 3))) == 0 && album.size() == 4,
                "listed once");
        check("m5".equals(album.newest().id), "and is the newest now");

        // On a newer one: it stays on it, by identity and not by place.
        album.step(ViewerMath.NEWER);
        shown = album.current();
        album.arrived(photos(photo("m6", 6), photo("m5", 5)));
        check(album.current() == shown && at(album).equals("m4") && album.peek(ViewerMath.NEWER).row.id.equals("m5"),
                "still the same one");

        // Several in one message keep together.
        MediaAlbum several = new MediaAlbum(photo("m5", 5),
                parts(part(1, NativeInbox.KIND_IMAGE), part(2, NativeInbox.KIND_VIDEO)), 1, 0);
        several.loaded(photos(photo("m5", 5)), null);
        several.arrived(photos(photo("m6", 6), photo("m5", 5), photo("m4", 4)));
        check(all(several).equals("m6 m5/2 m5/1 m4") && at(several).equals("m5/1"), "around the parts");

        // Ties go by ID, as the gallery orders them.
        MediaAlbum tied = opened(photo("b", 5));
        tied.loaded(photos(photo("b", 5)), null);
        tied.arrived(photos(photo("c", 5), photo("b", 5), photo("a", 5)));
        check(all(tied).equals("c b/0 a"), "newest first, ties by descending ID");

        // Below the oldest listed, the older pages bring it.
        MediaAlbum partial = opened(photo("m3", 3));
        partial.loaded(photos(photo("m3", 3), photo("m2", 2)), "a");
        check(partial.arrived(photos(photo("m3", 3), photo("m1", 1))) == 0 && partial.size() == 2, "left to paging");
        partial.loaded(photos(photo("m1", 1)), null);
        check(all(partial).equals("m3/0 m2 m1"), "which lists it once");

        // Before the gallery reaches the opened message, they wait with the other newer ones.
        MediaAlbum early = opened(photo("m3", 3));
        check("m3".equals(early.newest().id), "nothing read yet");
        early.loaded(photos(photo("m8", 8), photo("m7", 7)), "a");
        check("m8".equals(early.newest().id), "the newest waiting");
        check(early.arrived(photos(photo("m9", 9), photo("m8", 8), photo("m2", 2))) == 1 && early.size() == 1,
                "one more waits");
        early.loaded(photos(photo("m3", 3)), null);
        check(all(early).equals("m9 m8 m7 m3/0") && at(early).equals("m3/0"), "all in order");

        // Arrived, then the one on screen is withdrawn: step on as before.
        MediaAlbum withdrawn = opened(photo("m3", 3));
        withdrawn.loaded(photos(photo("m3", 3)), null);
        MediaAlbum.Check asked = withdrawn.checks().get(0);
        withdrawn.arrived(photos(photo("m4", 4), photo("m3", 3)));
        check(withdrawn.keep(asked, present()) == MediaAlbum.Outcome.MOVED && at(withdrawn).equals("m4"),
                "on to the one that arrived, which the older question did not judge");
        // And one that arrived can be withdrawn too.
        check(withdrawn.keep(withdrawn.checks().get(0), present()) == MediaAlbum.Outcome.EMPTY
                && withdrawn.arrived(photos(photo("m5", 5))) == 0, "nothing left, nothing to add to");
    }

    private static NativeGallery.Page page(String next, NativeInbox.Message... rows) {
        return new NativeGallery.Page(rows, next, false);
    }

    private static String ids(NativeInbox.Message[] rows) {
        StringBuilder out = new StringBuilder();
        for (NativeInbox.Message row : rows) out.append(row.id).append(' ');
        return out.toString().trim();
    }

    private static void newestEnd() {
        List<String> asked = new ArrayList<>();
        NativeInbox.Message mark = photo("m3", 3);
        check(ids(MediaAlbum.head(cursor -> {
            asked.add(String.valueOf(cursor));
            return page("a", photo("m4", 4), photo("m3", 3), photo("m2", 2));
        }, mark)).equals("m4 m3 m2") && asked.equals(Arrays.asList("null")), "one page reaches it");
        asked.clear();
        NativeInbox.Message[] read = MediaAlbum.head(cursor -> {
            asked.add(String.valueOf(cursor));
            if (cursor == null) return page("a", photo("m9", 9), photo("m8", 8));
            if ("a".equals(cursor)) return page("b");
            return page("c", photo("m2", 2));
        }, mark);
        check(ids(read).equals("m9 m8 m2") && asked.equals(Arrays.asList("null", "a", "b")),
                "reads on, through empty pages, until it has no gap");
        check(ids(MediaAlbum.head(cursor -> page(null, photo("m9", 9)), mark)).equals("m9"), "or the end");
        check(MediaAlbum.head(cursor -> cursor == null ? page("a", photo("m9", 9)) : null, mark) == null,
                "a part of the way is nothing");
        int[] reads = {0};
        check(MediaAlbum.head(cursor -> {
            ++reads[0];
            return page("a", photo("n" + reads[0], 1000 - reads[0]));
        }, mark) == null && reads[0] == MediaAlbum.NEWEST_PAGES, "and it gives up");
    }

    // ---- across a turn of the phone ----------------------------------------------------------------

    private static void turned() {
        MediaAlbum album = opened(photo("m3", 3));
        album.loading = true;
        album.failed = true;
        album.resume();
        check(album.wantsPage(), "a read the old screen was waiting for is asked again");
        album.loaded(photos(photo("m3", 3), photo("m2", 2)), null);

        ViewerKept kept = new ViewerKept("t", album);
        check(kept.item == album.current() && kept.position == -1 && kept.bars, "the entry on screen");
        byte[] bytes = {1, 2, 3};
        MediaData file = MediaData.of(bytes);
        kept.carry(part(0, 1), 4, file, true);
        check(kept.take(album.peek(ViewerMath.OLDER), 4) == null, "not for another entry");
        check(kept.take(album.current(), 5) == null, "nor another session");
        check(kept.take(album.current(), 4) == file && kept.loop(), "handed over");
        check(kept.take(album.current(), 4) == null, "once");
        kept.release();
        check(bytes[0] == 1, "what was taken is its taker's to let go");

        kept = new ViewerKept("t", album);
        kept.carry(part(0, 1), 4, file, false);
        kept.release();
        check(bytes[0] == 0 && bytes[2] == 0 && kept.take(album.current(), 4) == null, "unused, it is wiped");
    }

    private static void restoreOrigin() {
        MediaAlbum album = opened(photo("m3", 3));
        ViewerKept kept = new ViewerKept("t", album);
        check(kept.origin == ViewerKept.Origin.CHAT, "opened from the chat unless said otherwise");
        check(!kept.waits(true) && !kept.waits(false), "a viewer over the chat waits for nothing");

        // From a chat's shared media, which stood over its details.
        kept.origin = ViewerKept.Origin.SHARED_MEDIA;
        MediaData file = MediaData.of(new byte[] {1, 2, 3});
        kept.carry(part(0, 1), 4, file, false);
        check(kept.origin == ViewerKept.Origin.SHARED_MEDIA && kept.thread.equals("t") && kept.album == album,
                "the file and the album go on with the origin");
        check(kept.waits(true), "it waits while the details are being made");
        check(!kept.waits(false), "and opens at once when they are back, or were never there");
        check(kept.take(album.current(), 4) == file, "its file is still the one taken over");
        check(kept.origin == ViewerKept.Origin.SHARED_MEDIA, "taking it does not change where it goes");
        kept.release();
        check(kept.origin == ViewerKept.Origin.SHARED_MEDIA, "nor does letting go of it");
    }

    // ---- the one full file -----------------------------------------------------------------------

    private static final class Queue implements Executor {
        final ArrayDeque<Runnable> tasks = new ArrayDeque<>();
        public void execute(Runnable task) { tasks.add(task); }
        boolean next() {
            Runnable task = tasks.poll();
            if (task == null) return false;
            task.run();
            return true;
        }
        void drain() { while (next()) { } }
    }

    private static int alive, fetched;

    private static final class File implements MediaLoad.Resource {
        final String name;
        int releases;
        File(String name) {
            this.name = name;
            ++alive;
            ++fetched;
        }
        public void release() {
            if (releases++ == 0) --alive;
        }
    }

    private static final List<File> made = new ArrayList<>();
    private static final List<String> shown = new ArrayList<>();
    private static int mostAlive;

    private static MediaLoad.Job<File> fetching(String name) {
        return wanted -> {
            File file = new File(name);
            made.add(file);
            mostAlive = Math.max(mostAlive, alive);
            return file;
        };
    }

    private static void show(MediaLoad<File> load, String name) {
        load.show(fetching(name), file -> shown.add(file == null ? "failed" : file.name));
    }

    private static void fresh() {
        alive = fetched = mostAlive = 0;
        made.clear();
        shown.clear();
    }

    private static void oneAtATime() {
        fresh();
        Queue worker = new Queue(), main = new Queue();
        MediaLoad<File> load = new MediaLoad<>(worker, main);
        show(load, "a");
        worker.drain();
        main.drain();
        check(load.held() == made.get(0) && alive == 1 && shown.equals(Arrays.asList("a")), "shown and held");
        show(load, "b");
        check(load.held() == null && alive == 0, "the old one is released before the next is fetched");
        worker.drain();
        main.drain();
        show(load, "c");
        worker.drain();
        main.drain();
        check(alive == 1 && mostAlive == 1 && load.held().name.equals("c"), "never two");
    }

    private static void staleResults() {
        fresh();
        Queue worker = new Queue(), main = new Queue();
        MediaLoad<File> load = new MediaLoad<>(worker, main);

        // Swiped past before the worker started on it: not even fetched.
        show(load, "a");
        show(load, "b");
        worker.drain();
        main.drain();
        check(fetched == 1 && shown.equals(Arrays.asList("b")), "a passed entry is not fetched");

        // Fetched, then swiped away before it was handed over.
        load.release();
        fresh();
        show(load, "c");
        worker.drain();
        check(alive == 1, "waiting to be handed over");
        show(load, "d");
        check(alive == 0, "released at once, not when its turn comes");
        worker.drain();
        main.drain();
        check(shown.equals(Arrays.asList("d")) && alive == 1 && mostAlive == 1, "and never shown");

        // Swiped away while the worker was still fetching it.
        load.release();
        fresh();
        boolean[] told = new boolean[2];
        load.show(wanted -> {
            told[0] = wanted.getAsBoolean();
            File file = new File("e");
            made.add(file);
            show(load, "f");
            told[1] = wanted.getAsBoolean();
            return file;
        }, file -> shown.add("e"));
        worker.next();
        check(told[0] && !told[1], "the job can tell");
        check(made.get(0).releases == 1 && alive == 0, "released where it landed");
        worker.drain();
        main.drain();
        check(shown.equals(Arrays.asList("f")) && alive == 1, "only the entry on screen");
    }

    private static void releasedOnClose() {
        fresh();
        Queue worker = new Queue(), main = new Queue();
        MediaLoad<File> load = new MediaLoad<>(worker, main);
        show(load, "a");
        worker.drain();
        main.drain();
        load.close();
        check(alive == 0 && load.held() == null && made.get(0).releases == 1, "released on close");
        show(load, "b");
        check(worker.tasks.isEmpty() && fetched == 1, "nothing starts after close");

        MediaLoad<File> waiting = new MediaLoad<>(worker, main);
        show(waiting, "c");
        worker.drain();
        waiting.close();
        check(alive == 0, "one not yet handed over is released too");
        main.drain();
        MediaLoad<File> running = new MediaLoad<>(worker, main);
        running.show(wanted -> {
            running.close();
            File file = new File("d");
            made.add(file);
            return file;
        }, file -> shown.add("d"));
        worker.drain();
        main.drain();
        check(alive == 0 && shown.equals(Arrays.asList("a")), "and one still being fetched");
    }

    private static void failures() {
        fresh();
        Queue worker = new Queue(), main = new Queue();
        MediaLoad<File> load = new MediaLoad<>(worker, main);
        load.show(wanted -> { throw new IllegalStateException(); }, file -> shown.add(file == null ? "failed" : "?"));
        worker.drain();
        main.drain();
        check(shown.equals(Arrays.asList("failed")) && load.held() == null, "a failure is told");
        show(load, "a");
        worker.drain();
        main.drain();
        check(shown.equals(Arrays.asList("failed", "a")), "and can be tried again");
    }

    public static void main(String[] args) {
        zoom();
        gestures();
        paging();
        severalInOne();
        withdrawals();
        arrivals();
        newestEnd();
        turned();
        restoreOrigin();
        oneAtATime();
        staleResults();
        releasedOnClose();
        failures();
        System.out.println("MediaViewerTest: " + checks + " checks passed");
    }
}
