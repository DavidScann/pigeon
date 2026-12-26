package org.messengpui.nativeapp;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.TreeSet;
import java.util.function.Consumer;
import java.util.function.Supplier;

/** The recent photos of the attach sheet: what may be read, the queries made, the selection and the cache. */
public final class GalleryTest {
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    public static void main(String[] args) {
        permissionByVersion();
        openingCostsTheSameForAnyGallery();
        pagesFollowOnFromTheLast();
        selectionKeepsOrderAndStopsAtTheMost();
        changesAreFollowed();
        aSelectedOneThatVanishesIsDropped();
        aChangeWhileLoadingIsReadOnce();
        nothingAfterClose();
        cacheIsBounded();
        words();
        System.out.println("PASS " + assertions + " gallery assertions.");
    }

    private static final class Gallery implements GalleryModel.Source {
        final TreeSet<Long> ids = new TreeSet<>();
        final List<String> queries = new ArrayList<>();
        boolean failing;

        Gallery(int count) {
            for (long id = 1; id <= count; id++) ids.add(id);
        }

        @Override public List<GalleryModel.Item> page(long before, int limit) {
            queries.add("page " + limit);
            if (failing) return null;
            List<GalleryModel.Item> found = new ArrayList<>();
            for (long id : ids.headSet(before, false).descendingSet()) {
                if (found.size() == limit) break;
                found.add(new GalleryModel.Item(id, id % 5 == 0, "", "Photo, day " + id));
            }
            return found;
        }

        @Override public Set<Long> present(long[] asked) {
            queries.add("present " + asked.length);
            Set<Long> found = new HashSet<>();
            for (long id : asked) if (ids.contains(id)) found.add(id);
            return found;
        }
    }

    /** Work waits until the test lets it happen. */
    private static final class Screen implements GalleryModel.Runner, GalleryModel.Listener {
        final ArrayDeque<Runnable> waiting = new ArrayDeque<>();
        int changed, picked, gone;

        @Override public <T> void run(Supplier<T> work, Consumer<T> done) {
            waiting.add(() -> done.accept(work.get()));
        }
        void settle() { while (!waiting.isEmpty()) waiting.poll().run(); }
        @Override public void changed() { changed++; }
        @Override public void picked() { picked++; }
        @Override public void gone(int number) { gone += number; }
    }

    private static GalleryModel opened(Gallery gallery, Screen screen) {
        GalleryModel model = new GalleryModel(gallery, screen, screen, 3);
        model.start();
        screen.settle();
        return model;
    }

    private static Set<String> granted(String... names) { return new HashSet<>(Arrays.asList(names)); }

    private static GalleryAccess.State state(int sdk, String... names) {
        return GalleryAccess.of(sdk, granted(names)::contains);
    }

    private static void permissionByVersion() {
        for (int sdk = 26; sdk <= 32; sdk++) {
            check(Arrays.asList(GalleryAccess.wanted(sdk)).equals(Arrays.asList(GalleryAccess.STORAGE)),
                    "Android before 13 asks for storage");
            check(state(sdk, GalleryAccess.STORAGE) == GalleryAccess.State.ALL, "storage is enough before 13");
            check(state(sdk, GalleryAccess.IMAGES) == GalleryAccess.State.NONE, "the new names mean nothing before 13");
        }
        check(Arrays.asList(GalleryAccess.wanted(33)).equals(Arrays.asList(GalleryAccess.IMAGES, GalleryAccess.VIDEO)),
                "Android 13 asks for photos and videos");
        check(state(33, GalleryAccess.STORAGE) == GalleryAccess.State.NONE, "storage is nothing from 13");
        check(state(33, GalleryAccess.VIDEO) == GalleryAccess.State.ALL, "videos alone show something");
        check(state(33, GalleryAccess.PICKED) == GalleryAccess.State.NONE, "no picked photos before 14");
        for (int sdk = 34; sdk <= 36; sdk++) {
            check(GalleryAccess.wanted(sdk).length == 3, "Android 14 also asks for picked photos");
            check(state(sdk, GalleryAccess.PICKED) == GalleryAccess.State.SELECTED, "selected photos");
            check(state(sdk, GalleryAccess.PICKED, GalleryAccess.IMAGES) == GalleryAccess.State.ALL, "all of them");
            check(state(sdk) == GalleryAccess.State.NONE, "nothing granted");
        }
        check(!GalleryAccess.settingsOnly(false, false), "a first tap asks");
        check(!GalleryAccess.settingsOnly(true, true), "Android still asks after one refusal");
        check(GalleryAccess.settingsOnly(true, false), "after that only its settings can");
    }

    private static void openingCostsTheSameForAnyGallery() {
        for (int count : new int[]{50, 50_000}) {
            Gallery gallery = new Gallery(count);
            GalleryModel model = opened(gallery, new Screen());
            check(gallery.queries.equals(Arrays.asList("page 60")), "one query for one page, " + count);
            check(model.size() == Math.min(count, 60), "one page held, " + count);
            check(model.at(0).id == count, "newest first");
        }
        Gallery gallery = new Gallery(10);
        Screen screen = new Screen();
        GalleryModel model = opened(gallery, screen);
        model.showing(9);
        screen.settle();
        check(gallery.queries.size() == 1, "nothing more after the last page");
    }

    private static void pagesFollowOnFromTheLast() {
        Gallery gallery = new Gallery(150);
        Screen screen = new Screen();
        GalleryModel model = opened(gallery, screen);
        model.showing(10);
        check(screen.waiting.isEmpty(), "no page asked for far from the end");
        model.showing(40);
        model.showing(41);
        check(screen.waiting.size() == 1, "one page at a time");
        screen.settle();
        check(model.size() == 120 && model.at(60).id == 90 && model.at(119).id == 31, "the next page follows on");
        model.showing(119);
        screen.settle();
        check(model.size() == 150 && model.at(149).id == 1, "the last page");
        model.showing(149);
        check(screen.waiting.isEmpty(), "the end is known");
    }

    private static void selectionKeepsOrderAndStopsAtTheMost() {
        Screen screen = new Screen();
        GalleryModel model = opened(new Gallery(20), screen);
        check(model.toggle(model.at(4)) && model.toggle(model.at(1)) && model.toggle(model.at(2)), "three");
        check(model.order(16) == 1 && model.order(19) == 2 && model.order(18) == 3, "numbered in the order tapped");
        check(!model.toggle(model.at(0)) && model.count() == 3 && model.order(20) == 0, "no more than the most");
        check(model.toggle(model.at(4)), "tapping again takes it out");
        check(model.count() == 2 && model.order(19) == 1 && model.order(18) == 2, "the rest move up");
        check(model.selected().get(0).id == 19 && model.selected().get(1).id == 18, "sent in that order");
        check(screen.picked == 4 && screen.changed == 1, "a selection does not rebuild the grid");
        check(AttachChoices.MOST == 10, "the grid takes what a batch takes");
    }

    private static void changesAreFollowed() {
        Gallery gallery = new Gallery(100);
        Screen screen = new Screen();
        GalleryModel model = opened(gallery, screen);
        model.showing(59);
        screen.settle();
        gallery.ids.add(101L);
        gallery.ids.remove(70L);
        gallery.queries.clear();
        model.reload();
        screen.settle();
        check(gallery.queries.equals(Arrays.asList("page 100")), "what was loaded is read again in one query");
        check(model.at(0).id == 101 && model.size() == 100, "the new one comes first");
        for (int i = 0; i < model.size(); i++) check(model.at(i).id != 70, "the deleted one is gone");
        gallery.failing = true;
        model.reload();
        screen.settle();
        check(model.size() == 100, "a failed query changes nothing");
    }

    private static void aSelectedOneThatVanishesIsDropped() {
        Gallery gallery = new Gallery(100);
        Screen screen = new Screen();
        GalleryModel model = opened(gallery, screen);
        model.toggle(model.at(0));
        model.toggle(model.at(59));
        model.toggle(model.at(1));
        // New ones push the oldest selected item out of the rows read again. It still exists.
        for (long id = 101; id <= 110; id++) gallery.ids.add(id);
        gallery.ids.remove(100L);
        gallery.queries.clear();
        model.reload();
        screen.settle();
        check(gallery.queries.equals(Arrays.asList("page 60", "present 3")), "two queries with a selection");
        check(screen.gone == 1 && model.count() == 2, "only the deleted one is dropped, with a word");
        check(model.order(41) == 1 && model.order(99) == 2, "the others keep their order");
    }

    private static void aChangeWhileLoadingIsReadOnce() {
        Gallery gallery = new Gallery(100);
        Screen screen = new Screen();
        GalleryModel model = new GalleryModel(gallery, screen, screen, 3);
        model.start();
        model.reload();
        model.reload();
        gallery.ids.add(101L);
        screen.waiting.poll().run();
        screen.settle();
        check(gallery.queries.equals(Arrays.asList("page 60", "page 60")), "read once more, not once per change");
        check(model.at(0).id == 101 && model.size() == 60, "and up to date");
        Screen other = new Screen();
        GalleryModel again = opened(new Gallery(100), other);
        again.reload();
        again.showing(59);
        check(other.waiting.size() == 1, "no page while reading again");
    }

    private static void nothingAfterClose() {
        Gallery gallery = new Gallery(100);
        Screen screen = new Screen();
        GalleryModel model = new GalleryModel(gallery, screen, screen, 3);
        model.start();
        model.close();
        screen.settle();
        check(model.size() == 0 && screen.changed == 0, "a late page is let go");
        model.reload();
        model.start();
        model.showing(0);
        check(screen.waiting.isEmpty(), "no query after close");
        Screen other = new Screen();
        GalleryModel open = opened(new Gallery(10), other);
        open.toggle(open.at(0));
        open.close();
        check(open.size() == 0 && open.count() == 0, "close lets go of rows and selection");
    }

    private static void cacheIsBounded() {
        GalleryModel.Cache<int[]> cache = new GalleryModel.Cache<>(30, value -> value[0]);
        cache.put(1L, new int[]{10});
        cache.put(2L, new int[]{10});
        cache.put(3L, new int[]{10});
        check(cache.size() == 3 && cache.bytes() == 30, "up to the limit");
        cache.get(1L);
        cache.put(4L, new int[]{10});
        check(cache.get(2L) == null && cache.get(1L) != null && cache.bytes() == 30, "the longest unused goes");
        cache.put(4L, new int[]{5});
        check(cache.bytes() == 25, "a replaced value is not counted twice");
        for (long id = 10; id < 1000; id++) cache.put(id, new int[]{10});
        check(cache.size() == 3 && cache.bytes() == 30, "stays bounded");
        cache.clear();
        check(cache.size() == 0 && cache.bytes() == 0 && cache.get(1L) == null, "cleared");
    }

    private static void words() {
        check("0:07".equals(GalleryModel.length(7_000)), "seconds");
        check("12:30".equals(GalleryModel.length(750_000)), "minutes");
        check("1:02:03".equals(GalleryModel.length(3_723_000)), "hours");
        check("".equals(GalleryModel.length(0)), "unknown");
        check("Send (3)".equals(GalleryModel.send(3)), "send with a count");
        check("You may not select more than 10 photos and videos".equals(GalleryModel.tooMany(10)), "reference words");
        GalleryModel.Item video = new GalleryModel.Item(1, true, "0:07", "Video, 3 May 2026");
        check("Video, 3 May 2026, 0:07, selected, number 2".equals(GalleryModel.spoken(video, 2)), "spoken selected");
        check("Video, 3 May 2026, 0:07, Not selected".equals(GalleryModel.spoken(video, 0)), "spoken not selected");
        check(GalleryModel.columns(360) == 3 && GalleryModel.columns(412) == 4 && GalleryModel.columns(900) == 4,
                "three or four across");
    }
}
