package org.messengpui.nativeapp;

import android.view.View;
import android.widget.ImageView;
import java.util.ArrayList;
import java.util.List;

/**
 * The picture cells of a wall or a row that scrolls: those in view and half a screenful around it are given
 * their picture, and the others let go of theirs.
 */
final class LazyCells {
    interface Binder { void bind(ImageView cell, StickerList.Item item); }

    private final View scroller;
    private final boolean down;
    private final Binder binder;
    private final List<ImageView> cells = new ArrayList<>();
    /** Told after each look, as when it was scrolled. */
    Runnable moved = () -> { };
    private final List<StickerList.Item> items = new ArrayList<>();

    /** @param down whether {@code scroller} moves up and down, not sideways */
    LazyCells(View scroller, boolean down, Binder binder) {
        this.scroller = scroller;
        this.down = down;
        this.binder = binder;
        scroller.setOnScrollChangeListener((view, x, y, oldX, oldY) -> look(false));
        scroller.addOnLayoutChangeListener((view, l, t, r, b, ol, ot, or, ob) -> { if (r - l != or - ol || b - t != ob - ot) later(); });
    }

    void clear() {
        for (ImageView cell : cells) cell.setImageDrawable(null);
        cells.clear();
        items.clear();
    }

    void add(ImageView cell, StickerList.Item item) {
        cells.add(cell);
        items.add(item);
    }

    /** Looks again once the cells have their places. */
    void later() { scroller.post(() -> look(false)); }

    /** @param all gives every cell in view its picture again, as when one has come */
    void look(boolean all) {
        int size = down ? scroller.getHeight() : scroller.getWidth(), at = down ? scroller.getScrollY() : scroller.getScrollX();
        if (size == 0) return;
        for (int i = 0; i < cells.size(); i++) {
            ImageView cell = cells.get(i);
            int from = down ? cell.getTop() : cell.getLeft(), to = down ? cell.getBottom() : cell.getRight();
            boolean near = to > at - size / 2 && from < at + size + size / 2;
            if (!near) {
                if (cell.getDrawable() != null) cell.setImageDrawable(null);
            } else if (all || cell.getDrawable() == null) binder.bind(cell, items.get(i));
        }
        moved.run();
    }
}
