package org.messengpui.nativeapp;

import java.util.AbstractList;
import java.util.List;
import java.util.RandomAccess;

/** Immutable rows with constant-time indexing for ListView and shared blocks across pages. */
final class NativeInboxRows extends AbstractList<NativeInbox.Message> implements RandomAccess {
    private static final int WIDTH = 64;
    private final NativeInbox.Message[][] blocks;
    private final int start, size;

    /**
     * The newest message of a newest-first history, or -1. Event lines never carry a read mark.
     */
    static int head(List<NativeInbox.Message> rows) {
        for (int i = 0; i < rows.size(); i++) if (!rows.get(i).event()) return i;
        return -1;
    }

    /** Both inputs are immutable. Reuse the first page until another page adds rows. */
    static List<NativeInbox.Message> join(List<NativeInbox.Message> current,
            List<NativeInbox.Message> page, boolean prepend) {
        if (page.isEmpty()) return current;
        if (current.isEmpty()) return page;
        return new NativeInboxRows(current, page, prepend);
    }

    /** Copy only the affected block and its directory when local activity changes. */
    static List<NativeInbox.Message> replace(List<NativeInbox.Message> current, int index,
            NativeInbox.Message message) {
        if (index < 0 || index >= current.size()) throw new IndexOutOfBoundsException();
        return new NativeInboxRows(current, index, message);
    }

    private NativeInboxRows(List<NativeInbox.Message> current, int index, NativeInbox.Message message) {
        size = current.size();
        if (current instanceof NativeInboxRows) {
            NativeInboxRows old = (NativeInboxRows) current;
            start = old.start;
            blocks = old.blocks.clone();
            int block = (start + index) / WIDTH;
            blocks[block] = blocks[block].clone();
        } else {
            start = 0;
            blocks = new NativeInbox.Message[(size - 1) / WIDTH + 1][];
            copy(0, current);
        }
        int position = start + index;
        blocks[position / WIDTH][position % WIDTH] = message;
    }

    private NativeInboxRows(List<NativeInbox.Message> current, List<NativeInbox.Message> page,
            boolean prepend) {
        NativeInboxRows old = current instanceof NativeInboxRows ? (NativeInboxRows) current : null;
        int offset = old == null ? 0 : old.start;
        // Keep all previous rows in their original slots within each block.
        start = prepend ? Math.floorMod(offset - page.size(), WIDTH) : offset;
        size = Math.addExact(current.size(), page.size());
        int last = Math.addExact(start, size - 1);
        blocks = new NativeInbox.Message[last / WIDTH + 1][];
        int firstOld = prepend ? start + page.size() : start;
        if (old == null) {
            copy(firstOld, current);
        } else {
            System.arraycopy(old.blocks, 0, blocks, firstOld / WIDTH, old.blocks.length);
            // A partial boundary block can contain both old and new rows. Never
            // write into a block visible to a prior render or a saved viewport.
            int edge = prepend ? firstOld : firstOld + current.size();
            if (edge % WIDTH != 0) blocks[edge / WIDTH] = blocks[edge / WIDTH].clone();
        }
        copy(prepend ? start : firstOld + current.size(), page);
    }

    private void copy(int position, List<NativeInbox.Message> rows) {
        for (int i = 0; i < rows.size(); i++, position++) {
            int block = position / WIDTH;
            if (blocks[block] == null) blocks[block] = new NativeInbox.Message[WIDTH];
            blocks[block][position % WIDTH] = rows.get(i);
        }
    }

    @Override public int size() { return size; }

    @Override public NativeInbox.Message get(int index) {
        if (index < 0 || index >= size) throw new IndexOutOfBoundsException();
        int position = start + index;
        return blocks[position / WIDTH][position % WIDTH];
    }
}
