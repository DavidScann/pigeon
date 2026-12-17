package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Iterator;
import java.util.List;
import java.util.Random;
import java.util.RandomAccess;

import org.messengpui.nativeapp.NativeInbox.Message;
import org.messengpui.nativeapp.NativeInbox.Page;
import org.messengpui.nativeapp.NativeInboxController.Pane;

/** Exercise page merges through the controller against a plain list of the same objects. */
public final class NativeInboxRowsTest {
    private static int assertions;

    private static void check(boolean ok) {
        if (!ok) throw new AssertionError("Check " + (assertions + 1));
        assertions++;
    }

    private static void rejects(Class<? extends RuntimeException> type, Runnable action) {
        try {
            action.run();
        } catch (RuntimeException ex) {
            check(type.isInstance(ex));
            return;
        }
        throw new AssertionError("Expected " + type.getSimpleName());
    }

    private static void immutable(List<Message> rows) {
        check(rows instanceof RandomAccess);
        rejects(IndexOutOfBoundsException.class, () -> rows.get(-1));
        rejects(IndexOutOfBoundsException.class, () -> rows.get(rows.size()));
        rejects(UnsupportedOperationException.class, () -> rows.add(null));
        if (rows.isEmpty()) return;
        rejects(UnsupportedOperationException.class, () -> rows.set(0, null));
        rejects(UnsupportedOperationException.class, () -> rows.remove(0));
        rejects(UnsupportedOperationException.class, rows::clear);
        rejects(UnsupportedOperationException.class, () -> rows.subList(0, 1).clear());
        Iterator<Message> iterator = rows.iterator();
        check(iterator.next() == rows.get(0));
        rejects(UnsupportedOperationException.class, iterator::remove);
    }

    private static Message[] messages(int count) {
        Message[] data = new Message[count];
        for (int i = 0; i < count; i++) {
            data[i] = new Message("m" + i, "thread", "peer", i % 3 == 0 ? "Tea" : "Coffee", i);
        }
        return data;
    }

    private static void filtered() {
        immutable(new Page(null, null, 0).messages);
        Page first = new Page(messages(100), "older1", "newer", 0);
        Pane pane = Pane.EMPTY.merge(first, " TEA ", false).at(7, -19);
        check(pane.rows.size() == 34);
        immutable(pane.rows);
        Pane empty = pane.merge(new Page(messages(0), "older2", 0), "tea", false);
        check(empty.rows == pane.rows && "older2".equals(empty.nextCursor));
        Pane missed = empty.merge(new Page(messages(80), "older3", 0), "missing", false);
        check(missed.rows == pane.rows && "older3".equals(missed.nextCursor));
        check(missed.firstVisible == 7 && missed.topOffsetPx == -19);
        Pane more = missed.merge(new Page(messages(100), null, 0), "tea", false);
        check(more.rows.size() == 68 && more.nextCursor == null && "newer".equals(more.newerCursor));
        check(more.rows.get(33) == first.messages.get(99) && more.rows.get(34).timestampMs == 0);
        Pane failed = more.merge(Page.failure(NativeInbox.Error.BUSY), "", true);
        check(failed.rows == more.rows && failed.retryNewer && failed.error == NativeInbox.Error.BUSY);
        check(more.error == NativeInbox.Error.NONE && more.rows.size() == 68);
    }

    private static void exercise(int[] lengths, Random random) {
        List<Message> expected = new ArrayList<>();
        List<List<Message>> snapshots = new ArrayList<>();
        List<List<Message>> originals = new ArrayList<>();
        Pane pane = Pane.EMPTY.at(0, -13);
        int before = 0;
        String older = null, newer = null;
        for (int i = 0; i < lengths.length; i++) {
            boolean prepend = i > 0 && (random == null ? i % 3 != 0 : random.nextBoolean());
            Message[] data = messages(lengths[i]);
            Page page = new Page(data, "older" + i, "newer" + i, 0);
            expected.addAll(prepend ? 0 : expected.size(), Arrays.asList(data));
            Arrays.fill(data, null);
            if (prepend) before += data.length;
            else older = page.nextCursor;
            if (prepend || i == 0) newer = page.newerCursor;
            pane = pane.merge(page, "", prepend);
            if (i == 0 && data.length != 0) check(pane.rows == page.messages);
            check(pane.loaded && pane.error == NativeInbox.Error.NONE);
            check(pane.nextCursor == older && pane.newerCursor == newer);
            check(pane.newerCount == before && pane.firstVisible == before && pane.topOffsetPx == -13);
            check(pane.rows.size() == expected.size());
            if (random != null && !expected.isEmpty()) {
                int index = random.nextInt(expected.size());
                check(pane.rows.get(index) == expected.get(index));
            }
            if (random == null || i % 37 == 0 || i == lengths.length - 1) {
                immutable(page.messages);
                immutable(pane.rows);
                snapshots.add(pane.rows);
                originals.add(new ArrayList<>(expected));
            }
        }
        // A later merge at either boundary must never alter a retained list.
        for (int i = 0; i < snapshots.size(); i++) {
            check(originals.get(i).equals(snapshots.get(i)));
            check(snapshots.get(i).equals(originals.get(i)));
        }
    }

    private static void replacement() {
        List<Message> first = new Page(messages(100), "c1", 0).messages;
        List<Message> second = NativeInboxRows.join(first, new Page(messages(11), "c2", 0).messages, true);
        List<Message> third = NativeInboxRows.join(second, first, false);
        Message replacement = new Message("new", "id", "sender", "replacement", 91);
        for (List<Message> rows : Arrays.asList(first, second, third)) {
            for (int index = 0; index < rows.size(); index++) {
                List<Message> changed = NativeInboxRows.replace(rows, index, replacement);
                check(changed.size() == rows.size() && changed.get(index) == replacement);
                check(rows.get(index) != replacement);
                int neighbor = (index + 1) % rows.size();
                check(changed.get(neighbor) == rows.get(neighbor));
                if (index % 31 == 0) immutable(changed);
            }
        }
        rejects(IndexOutOfBoundsException.class, () -> NativeInboxRows.replace(second, -1, replacement));
        rejects(IndexOutOfBoundsException.class, () -> NativeInboxRows.replace(first, first.size(), replacement));
        Pane original = Pane.EMPTY.merge(new Page(messages(100), "more", 0), "", false).at(37, -19);
        NativeInbox.Preview local = new NativeInbox.Preview(5, true, 1, "new");
        Pane updated = original.withPreview("thread", local);
        check(updated != original && updated.firstVisible == 37 && updated.topOffsetPx == -19
                && "more".equals(updated.nextCursor) && updated.generation == original.generation);
        check(original.rows.get(0).preview == null && updated.rows.get(0).preview == local);
        check(updated.withPreview("other", local) == updated && updated.withPreview("thread", null) == updated);
        check(updated.withPreview("thread", new NativeInbox.Preview(4, false, 0, "")) == updated);
    }

    public static void main(String[] args) {
        filtered();
        replacement();
        for (int first : new int[]{0, 1, 63, 64, 65, 100}) {
            for (int next : new int[]{0, 1, 63, 64, 65, 100}) {
                exercise(new int[]{first, next, 64, 1, 63, 65, 100, 0}, null);
            }
        }
        Random random = new Random(0xba24);
        int[] lengths = new int[1000];
        for (int i = 0; i < lengths.length; i++) lengths[i] = random.nextInt(101);
        exercise(lengths, random);
        System.out.println("PASS immutable inbox pages and snapshots, " + assertions + " assertions");
    }
}
