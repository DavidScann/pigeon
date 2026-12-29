package org.messengpui.nativeapp;

/** How the tiles of {@link CallGrid} share the screen. No Android classes, host-tested. */
final class TileMath {
    /** Left, top, right and bottom of each tile, one after the other. */
    final int[] edges;
    /** How high all of them are, which is more than the room where they have to be scrolled. */
    final int height;
    final int columns;

    private TileMath(int[] edges, int height, int columns) { this.edges = edges; this.height = height; this.columns = columns; }

    /** As many columns as make the tiles largest. Where they would be smaller than {@code least}, they are scrolled through. */
    static TileMath lay(int count, int width, int room, int gap, int least) {
        if (count <= 0 || width <= 0) return new TileMath(new int[0], 0, 0);
        int columns = 1, best = -1, most = 1;
        for (int tried = 1; tried <= count; tried++) {
            int wide = part(width, tried, gap);
            if (tried > 1 && wide < least) break;
            most = tried;
            int side = Math.min(wide, part(room, rows(count, tried), gap));
            if (side > best) { best = side; columns = tried; }
        }
        int high = part(room, rows(count, columns), gap);
        if (high < least) {
            columns = most;
            high = Math.max(least, Math.min(part(width, columns, gap), Math.max(least, room)));
        }
        int rows = rows(count, columns), wide = part(width, columns, gap);
        int[] edges = new int[4 * count];
        for (int i = 0; i < count; i++) {
            int row = i / columns, inRow = row == rows - 1 ? count - row * columns : columns;
            // One left over under a pair is as wide as the pair. More columns keep their size and stand in the middle.
            boolean over = columns == 2 && inRow == 1;
            int own = over ? width : wide, start = over ? 0 : (width - inRow * wide - (inRow - 1) * gap) / 2;
            edges[4 * i] = start + (i % columns) * (own + gap);
            edges[4 * i + 1] = row * (high + gap);
            edges[4 * i + 2] = edges[4 * i] + own;
            edges[4 * i + 3] = edges[4 * i + 1] + high;
        }
        return new TileMath(edges, rows * high + (rows - 1) * gap, columns);
    }

    private static int rows(int count, int columns) { return (count + columns - 1) / columns; }

    private static int part(int whole, int parts, int gap) { return (whole - (parts - 1) * gap) / parts; }
}
