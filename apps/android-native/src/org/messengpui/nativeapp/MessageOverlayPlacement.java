package org.messengpui.nativeapp;

/**
 * Where the held message and the pill of quick reactions go, in pixels from the top of the overlay. The
 * message stays where it is when it can, and otherwise moves no farther than it must. No Android types.
 */
final class MessageOverlayPlacement {
    /** Where the message's top edge goes. It may lie above the slot when the message is taller than it. */
    final int top;
    /** The part of the screen the message is drawn in. */
    final int slotTop, slotBottom;
    final boolean pillAbove;
    final int pillTop;

    private MessageOverlayPlacement(int top, int slotTop, int slotBottom, boolean pillAbove, int pillTop) {
        this.top = top;
        this.slotTop = slotTop;
        this.slotBottom = slotBottom;
        this.pillAbove = pillAbove;
        this.pillTop = pillTop;
    }

    /**
     * @param areaTop    the highest the message or pill may start
     * @param areaBottom the lowest they may end: the top of the action bar
     * @param top        where the message is now
     * @param pill       the pill's height, or 0 when there is none
     * @param gap        the space kept between the pill and the message
     */
    static MessageOverlayPlacement place(int areaTop, int areaBottom, int top, int height, int pill, int gap) {
        int room = pill == 0 ? 0 : pill + gap;
        if (height + room <= areaBottom - areaTop) {
            if (pill == 0) {
                int moved = clamp(top, areaTop, areaBottom - height);
                return new MessageOverlayPlacement(moved, moved, moved + height, true, moved);
            }
            // The pill above the message, or else below it, whichever moves the message least.
            int above = clamp(top, areaTop + room, areaBottom - height);
            int below = clamp(top, areaTop, areaBottom - height - room);
            if (Math.abs(above - top) <= Math.abs(below - top)) {
                return new MessageOverlayPlacement(above, above, above + height, true, above - room);
            }
            return new MessageOverlayPlacement(below, below, below + height, false, below + height + gap);
        }
        // Taller than the space: the pill takes the top and the message shows the part that was in view.
        int slot = Math.min(areaTop + room, areaBottom);
        int moved = clamp(top, areaBottom - height, slot);
        return new MessageOverlayPlacement(moved, slot, areaBottom, true, areaTop);
    }

    private static int clamp(int value, int low, int high) {
        return Math.max(low, Math.min(high, value));
    }
}
