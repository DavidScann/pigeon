package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;

/**
 * Which actions a held message has, their order, and which of them go under More. The arrangement follows
 * what the owner knows of Messenger, not a capture: an implementation choice. No Android types, so host
 * tests can load it.
 */
final class MessageActions {
    /** Listed in the order they are offered. The labels are Messenger's where it has them. */
    enum Action {
        REPLY("Reply"), COPY("Copy"), FORWARD("Forward"), EDIT("Edit"), UNSEND("Unsend"),
        SHARE("Share"), COPY_LINK("Copy link"), PIN("Pin"), UNPIN("Unpin"), REMIND("Set a reminder"), BUMP("Bump"),
        REMOVE_FOR_YOU("Remove for you"), REMOVE_FROM_DEVICE("Remove from this device");

        final String label;

        Action(String label) { this.label = label; }

        /** Whether the action may stand in the bar. The others are always under More. */
        boolean primary() { return this == REPLY || this == COPY || this == FORWARD || this == EDIT || this == UNSEND; }
    }

    /** What a long press knows about the message and what can be done with it now. */
    static final class Facts {
        int kind = NativeInbox.KIND_TEXT;
        boolean own;
        String body = "";
        LinkCard card;
        /** False once the chat no longer holds the message: it expired or was removed. */
        boolean saved = true;
        boolean unsent;
        boolean pinned;
        /** Sending is on and this chat takes a message now: not a request, spam or blocked chat. */
        boolean sendable;
        /** The send bar can edit or unsend in this chat now. */
        boolean modifiable;
        boolean forwardable;
        /** Its photo, video or file can be fetched now, to be copied. */
        boolean copyable;
        /** This phone can copy, share and remove. */
        boolean tools;
        boolean reminders;
        /** {@link #NO_REMOVAL}, or how the chat can forget a message. */
        int removal;
        /** An encrypted chat would take a pin or unpin of this message. */
        boolean sealedPin;
        /** This chat takes a bump now. */
        boolean bumpable;
    }

    /** As {@code NativeInboxView.Features.removalKind} answers. */
    static final int NO_REMOVAL = 0, FOR_YOU = 1, FROM_DEVICE = 2;

    /** The bar at the bottom edge, and what More holds. */
    static final class Layout {
        final List<Action> bar, more;
        /** The bar ends with More. It may still be waiting to learn what it holds. */
        final boolean hasMore;

        Layout(List<Action> bar, List<Action> more, boolean hasMore) {
            this.bar = Collections.unmodifiableList(bar);
            this.more = Collections.unmodifiableList(more);
            this.hasMore = hasMore;
        }
    }

    private MessageActions() {}

    /** A message that is gone, unsent or an event line has nothing to offer. */
    private static boolean actionable(Facts f) {
        return f.saved && !f.unsent && f.kind != NativeInbox.KIND_EVENT;
    }

    static boolean reactions(Facts f) { return actionable(f) && f.sendable; }

    static List<Action> available(Facts f) {
        List<Action> out = new ArrayList<>();
        if (!actionable(f)) return out;
        boolean linked = f.card != null && f.card.openable();
        if (f.sendable) out.add(Action.REPLY);
        if (f.tools && (NativeInboxController.hasQueryText(f.body) || f.copyable)) out.add(Action.COPY);
        if (f.tools && f.forwardable && !NativeInbox.Message.unshown(f.kind)) out.add(Action.FORWARD);
        // A card without words of its own has no text to edit.
        if (f.own && f.modifiable && f.kind == NativeInbox.KIND_TEXT && (f.card == null || !f.body.isEmpty())) {
            out.add(Action.EDIT);
        }
        if (f.own && f.modifiable) out.add(Action.UNSEND);
        if (f.tools && NativeInboxController.hasQueryText(shareText(f.body, f.card))) out.add(Action.SHARE);
        if (f.tools && linked) out.add(Action.COPY_LINK);
        // Removing for the account is offered in exactly the unencrypted chats a pin is: open, sending on.
        // An encrypted chat says so for each message.
        if (f.tools && (f.removal == FOR_YOU || f.sealedPin)) out.add(f.pinned ? Action.UNPIN : Action.PIN);
        if (f.tools && f.reminders && f.kind != NativeInbox.KIND_VIEW_ONCE) out.add(Action.REMIND);
        if (f.bumpable && f.kind != NativeInbox.KIND_BUMPED && f.kind != NativeInbox.KIND_VIEW_ONCE) out.add(Action.BUMP);
        if (f.tools && f.removal == FOR_YOU) out.add(Action.REMOVE_FOR_YOU);
        if (f.tools && f.removal == FROM_DEVICE) out.add(Action.REMOVE_FROM_DEVICE);
        return out;
    }

    /** Copy takes the words of a message that has some, and its file otherwise. A document's are only its name. */
    static boolean copiesText(int kind, String body) {
        return kind != NativeInbox.KIND_DOCUMENT && kind != NativeInbox.KIND_AUDIO
                && NativeInboxController.hasQueryText(body);
    }

    /** What a card is shared as: its text and link. */
    static String shareText(String body, LinkCard card) {
        return card == null ? body : card.asText(body);
    }

    /**
     * Splits the actions between a bar of {@code capacity} places and More. More takes the last place when
     * something does not belong in the bar or does not fit. {@code pending} keeps that place while it is
     * not yet known whether the chat can remove the message.
     */
    static Layout arrange(List<Action> actions, int capacity, boolean pending) {
        List<Action> bar = new ArrayList<>(), more = new ArrayList<>(), rest = new ArrayList<>();
        for (Action action : actions) (action.primary() ? bar : rest).add(action);
        if (!pending && rest.isEmpty() && bar.size() <= capacity) return new Layout(bar, more, false);
        while (bar.size() > Math.max(0, capacity - 1)) more.add(0, bar.remove(bar.size() - 1));
        more.addAll(rest);
        return new Layout(bar, more, true);
    }

    /** How many places the bar has: more on a wider screen, fewer with large text. */
    static int capacity(int widthDp, float fontScale) {
        int place = Math.max(60, Math.round(52 * fontScale));
        return Math.max(2, widthDp / place);
    }

    /** The quick reactions, in order. */
    static final List<String> QUICK = Collections.unmodifiableList(Arrays.asList(
            "\u2764\uFE0F", "\uD83D\uDE06", "\uD83D\uDE2E", "\uD83D\uDE22", "\uD83D\uDE21", "\uD83D\uDC4D"));

    /** The quick reactions, and after them the viewer's own when it is another, so a tap can remove it. */
    static List<String> reactionChoices(String mine) {
        List<String> out = new ArrayList<>(QUICK);
        if (mine == null || mine.isEmpty()) return out;
        for (String emoji : QUICK) if (sameReaction(emoji, mine)) return out;
        out.add(mine);
        return out;
    }

    /** The same reaction, however its presentation selector was saved. */
    static boolean sameReaction(String a, String b) {
        return a != null && b != null && a.replace("\uFE0F", "").equals(b.replace("\uFE0F", ""));
    }
}
