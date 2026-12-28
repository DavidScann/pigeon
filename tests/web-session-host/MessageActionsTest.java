package org.messengpui.nativeapp;

import java.util.Arrays;
import java.util.List;

public final class MessageActionsTest {
    private static int checks;

    private static void same(Object expected, Object actual, String what) {
        checks++;
        if (!expected.equals(actual)) {
            throw new AssertionError(what + ": expected " + expected + " but was " + actual);
        }
    }

    private static final String LINK = "https://example.org/a";

    private static LinkCard linkCard() {
        return new LinkCard("Title", "", LINK, "example.org", false, 1, false);
    }

    /** A saved message in an ordinary chat that takes sends, on a phone with the chat tools. */
    private static MessageActions.Facts facts(int kind, String body, LinkCard card, boolean own) {
        MessageActions.Facts f = new MessageActions.Facts();
        f.kind = kind;
        f.body = body;
        f.card = card;
        f.own = own;
        f.sendable = true;
        f.modifiable = true;
        // As WebChatTools.canForward answers: text with words, or a part that can be fetched.
        f.forwardable = kind == NativeInbox.KIND_TEXT ? !body.trim().isEmpty() || card != null
                : kind != NativeInbox.KIND_OTHER;
        // As WebChatTools.canCopyFile answers.
        f.copyable = kind == NativeInbox.KIND_IMAGE || kind == NativeInbox.KIND_VIDEO
                || kind == NativeInbox.KIND_AUDIO || kind == NativeInbox.KIND_DOCUMENT;
        f.tools = true;
        f.removal = MessageActions.FOR_YOU;
        return f;
    }

    private static final class Sample {
        final String name, body;
        final int kind;
        final LinkCard card;

        Sample(String name, int kind, String body, LinkCard card) {
            this.name = name;
            this.kind = kind;
            this.body = body;
            this.card = card;
        }
    }

    private static final Sample[] SAMPLES = {
            new Sample("text", NativeInbox.KIND_TEXT, "words", null),
            new Sample("photo", NativeInbox.KIND_IMAGE, "", null),
            new Sample("captioned photo", NativeInbox.KIND_IMAGE, "words", null),
            new Sample("video", NativeInbox.KIND_VIDEO, "", null),
            new Sample("voice", NativeInbox.KIND_VOICE, "", null),
            new Sample("audio", NativeInbox.KIND_AUDIO, "", null),
            new Sample("file", NativeInbox.KIND_DOCUMENT, "", null),
            new Sample("sticker", NativeInbox.KIND_STICKER, "", null),
            new Sample("other", NativeInbox.KIND_OTHER, "", null),
            new Sample("view-once line", NativeInbox.KIND_VIEW_ONCE, "", null),
            new Sample("location line", NativeInbox.KIND_LOCATION, "", null),
            new Sample("camera line", NativeInbox.KIND_CAMERA, "", null),
            new Sample("card", NativeInbox.KIND_TEXT, "", linkCard()),
            new Sample("card with words", NativeInbox.KIND_TEXT, "words", linkCard()),
    };

    private static String names(List<MessageActions.Action> actions) {
        StringBuilder out = new StringBuilder();
        for (MessageActions.Action action : actions) out.append(out.length() == 0 ? "" : ",").append(action);
        return out.toString();
    }

    /** What the sample offers, written out so that it does not follow the code under test. */
    private static String expected(Sample s, boolean own, boolean sends, boolean modifies, boolean encrypted) {
        StringBuilder out = new StringBuilder();
        boolean text = s.kind == NativeInbox.KIND_TEXT;
        boolean words = !s.body.isEmpty();
        if (sends) out.append("REPLY,");
        boolean file = s.name.contains("photo") || s.name.equals("video") || s.name.equals("audio")
                || s.name.equals("file");
        if (words || file) out.append("COPY,");
        // A line about what came has nothing to send on, whatever the caller thought.
        if (s.kind < NativeInbox.KIND_VIEW_ONCE && s.kind != NativeInbox.KIND_OTHER) out.append("FORWARD,");
        if (own && modifies && text && (s.card == null || words)) out.append("EDIT,");
        if (own && modifies) out.append("UNSEND,");
        if (words || s.card != null) out.append("SHARE,");
        if (s.card != null) out.append("COPY_LINK,");
        out.append(encrypted ? "REMOVE_FROM_DEVICE" : "PIN,REMOVE_FOR_YOU");
        return out.toString();
    }

    private static void everyKind() {
        for (Sample s : SAMPLES) {
            for (boolean own : new boolean[]{false, true}) {
                for (boolean encrypted : new boolean[]{false, true}) {
                    int removal = encrypted ? MessageActions.FROM_DEVICE : MessageActions.FOR_YOU;
                    String what = (own ? "own " : "received ") + (encrypted ? "encrypted " : "plain ") + s.name;

                    MessageActions.Facts on = facts(s.kind, s.body, s.card, own);
                    on.removal = removal;
                    same(expected(s, own, true, true, encrypted), names(MessageActions.available(on)), what);
                    same(true, MessageActions.reactions(on), what + " reactions");

                    // Sending off, and a request, spam or blocked chat: nothing goes to the network.
                    MessageActions.Facts off = facts(s.kind, s.body, s.card, own);
                    off.removal = removal;
                    off.sendable = false;
                    off.modifiable = false;
                    same(expected(s, own, false, false, encrypted), names(MessageActions.available(off)),
                            what + " with sending off");
                    same(false, MessageActions.reactions(off), what + " reactions with sending off");

                    // Where a chat takes messages but cannot edit or unsend, only those two are missing.
                    MessageActions.Facts fixed = facts(s.kind, s.body, s.card, own);
                    fixed.removal = removal;
                    fixed.modifiable = false;
                    same(expected(s, own, true, false, encrypted), names(MessageActions.available(fixed)),
                            what + " without edit or unsend");

                    MessageActions.Facts unsent = facts(s.kind, s.body, s.card, own);
                    unsent.unsent = true;
                    same("", names(MessageActions.available(unsent)), "unsent " + what);
                    same(false, MessageActions.reactions(unsent), "unsent " + what + " reactions");

                    MessageActions.Facts expired = facts(s.kind, s.body, s.card, own);
                    expired.saved = false;
                    same("", names(MessageActions.available(expired)), "expired " + what);
                    same(false, MessageActions.reactions(expired), "expired " + what + " reactions");
                }
            }
        }
        MessageActions.Facts event = facts(NativeInbox.KIND_EVENT, "A call ended", null, true);
        same("", names(MessageActions.available(event)), "event line");
        same(false, MessageActions.reactions(event), "event line reactions");

        // Without the chat tools nothing can be copied, shared or removed.
        MessageActions.Facts bare = facts(NativeInbox.KIND_TEXT, "words", linkCard(), true);
        bare.tools = false;
        same("REPLY,EDIT,UNSEND", names(MessageActions.available(bare)), "no tools");
        MessageActions.Facts unknown = facts(NativeInbox.KIND_TEXT, "words", null, false);
        unknown.removal = MessageActions.NO_REMOVAL;
        unknown.forwardable = false;
        same("REPLY,COPY,SHARE", names(MessageActions.available(unknown)), "no removal, not forwardable");
        same("", names(MessageActions.available(new MessageActions.Facts())), "nothing known");
    }

    /** Copy takes the words when there are some. */
    private static void copying() {
        MessageActions.Facts photo = facts(NativeInbox.KIND_IMAGE, "", null, false);
        same(false, MessageActions.copiesText(photo.kind, photo.body), "a photo is copied itself");
        same(true, MessageActions.copiesText(NativeInbox.KIND_IMAGE, "words"), "a caption is copied");
        same(false, MessageActions.copiesText(NativeInbox.KIND_DOCUMENT, "notes.txt"), "a file is, not its name");
        photo.copyable = false;
        same("REPLY,FORWARD,PIN,REMOVE_FOR_YOU", names(MessageActions.available(photo)), "a photo out of reach");
    }

    private static void pins() {
        MessageActions.Facts pinned = facts(NativeInbox.KIND_TEXT, "words", null, false);
        pinned.pinned = true;
        same("REPLY,COPY,FORWARD,SHARE,UNPIN,REMOVE_FOR_YOU", names(MessageActions.available(pinned)), "pinned");
        // Encrypted chats, a held or blocked chat, and sending off offer neither.
        for (int removal : new int[]{ MessageActions.FROM_DEVICE, MessageActions.NO_REMOVAL }) {
            pinned.removal = removal;
            String offered = names(MessageActions.available(pinned));
            same(false, offered.contains("PIN"), "no pin without a plain chat: " + offered);
        }
        // An encrypted chat says for each message whether it takes a pin.
        MessageActions.Facts sealed = facts(NativeInbox.KIND_TEXT, "words", null, false);
        sealed.removal = MessageActions.FROM_DEVICE;
        sealed.sealedPin = true;
        same("REPLY,COPY,FORWARD,SHARE,PIN,REMOVE_FROM_DEVICE", names(MessageActions.available(sealed)), "sealed");
        sealed.pinned = true;
        same("REPLY,COPY,FORWARD,SHARE,UNPIN,REMOVE_FROM_DEVICE", names(MessageActions.available(sealed)),
                "sealed pinned");
        sealed.unsent = true;
        same("", names(MessageActions.available(sealed)), "sealed unsent");
        same("Pin", MessageActions.Action.PIN.label, "label");
        same("Unpin", MessageActions.Action.UNPIN.label, "label");
        same(false, MessageActions.Action.PIN.primary() || MessageActions.Action.UNPIN.primary(), "under More");
    }

    private static void layout(MessageActions.Facts f, int capacity, boolean pending, String bar, String more,
            String what) {
        MessageActions.Layout made = MessageActions.arrange(MessageActions.available(f), capacity, pending);
        same(bar, names(made.bar), what + " bar");
        same(more, names(made.more), what + " more");
        same(!more.isEmpty() || pending, made.hasMore, what + " has More");
    }

    private static void underMore() {
        MessageActions.Facts own = facts(NativeInbox.KIND_TEXT, "words", null, true);
        layout(own, 6, false, "REPLY,COPY,FORWARD,EDIT,UNSEND", "SHARE,PIN,REMOVE_FOR_YOU", "own text, wide");
        layout(own, 4, false, "REPLY,COPY,FORWARD", "EDIT,UNSEND,SHARE,PIN,REMOVE_FOR_YOU", "own text, four");
        layout(own, 2, false, "REPLY", "COPY,FORWARD,EDIT,UNSEND,SHARE,PIN,REMOVE_FOR_YOU", "own text, two");
        MessageActions.Facts received = facts(NativeInbox.KIND_IMAGE, "", null, false);
        layout(received, 6, false, "REPLY,COPY,FORWARD", "PIN,REMOVE_FOR_YOU", "received photo");

        // More is absent when everything fits and nothing belongs under it.
        received.removal = MessageActions.NO_REMOVAL;
        layout(received, 6, false, "REPLY,COPY,FORWARD", "", "nothing for More");
        layout(received, 3, false, "REPLY,COPY,FORWARD", "", "exactly full");
        // While the chat has not said how it removes a message, the place is kept.
        layout(received, 6, true, "REPLY,COPY,FORWARD", "", "removal unknown");
        layout(received, 2, true, "REPLY", "COPY,FORWARD", "removal unknown, full");

        same(6, MessageActions.capacity(411, 1f), "a phone");
        same(3, MessageActions.capacity(360, 2f), "large text");
        same(6, MessageActions.capacity(360, .85f), "small text");
        same(2, MessageActions.capacity(100, 2f), "never under two");
    }

    private static void quickReactions() {
        List<String> quick = Arrays.asList("\u2764\uFE0F", "\uD83D\uDE06", "\uD83D\uDE2E", "\uD83D\uDE22",
                "\uD83D\uDE21", "\uD83D\uDC4D");
        same(quick, MessageActions.reactionChoices(null), "no reaction");
        same(quick, MessageActions.reactionChoices(""), "empty reaction");
        same(quick, MessageActions.reactionChoices("\u2764"), "a heart without its selector");
        same(7, MessageActions.reactionChoices("\uD83C\uDF89").size(), "another reaction can be removed");
        same("\uD83C\uDF89", MessageActions.reactionChoices("\uD83C\uDF89").get(6), "after the six");
        same(true, MessageActions.sameReaction("\u2764\uFE0F", "\u2764"), "same heart");
        same(false, MessageActions.sameReaction("\u2764", "\uD83D\uDC4D"), "different");
        same(false, MessageActions.sameReaction(null, "\u2764"), "none");
    }

    /** Area 0 to 1000, a pill 100 high and a gap of 10. */
    private static void at(int top, int height, int moved, boolean pillAbove, int pillTop, String what) {
        MessageOverlayPlacement p = MessageOverlayPlacement.place(0, 1000, top, height, 100, 10);
        same(moved, p.top, what + " top");
        same(pillAbove, p.pillAbove, what + " side");
        same(pillTop, p.pillTop, what + " pill");
    }

    private static void placement() {
        at(400, 200, 400, true, 290, "room above: stays");
        at(20, 200, 20, false, 230, "near the top: pill below");
        at(900, 200, 800, true, 690, "under the bar: lifted");
        at(-300, 200, 0, false, 210, "above the screen: brought down");
        // Neither side fits where it is, so it moves the shorter way.
        at(50, 880, 10, false, 900, "tall, near the top");
        at(100, 880, 110, true, 0, "tall, a little low");

        MessageOverlayPlacement tall = MessageOverlayPlacement.place(0, 1000, -500, 2000, 100, 10);
        same(-500, tall.top, "very tall keeps what was in view");
        same(110, tall.slotTop, "very tall slot");
        same(1000, tall.slotBottom, "very tall slot end");
        same(0, tall.pillTop, "very tall pill");

        MessageOverlayPlacement plain = MessageOverlayPlacement.place(0, 1000, 950, 200, 0, 10);
        same(800, plain.top, "no pill: only lifted clear of the bar");
        for (int top = -1500; top <= 1500; top += 50) {
            for (int height = 20; height <= 1500; height += 60) {
                MessageOverlayPlacement p = MessageOverlayPlacement.place(0, 1000, top, height, 100, 10);
                int shownTop = Math.max(p.top, p.slotTop), shownBottom = Math.min(p.top + height, p.slotBottom);
                checks++;
                if (shownBottom <= shownTop || shownBottom > 1000 || p.pillTop < 0 || p.pillTop + 100 > 1000
                        || (p.pillTop < shownBottom && p.pillTop + 100 > shownTop)) {
                    throw new AssertionError("top " + top + " height " + height + ": shown " + shownTop + ".."
                            + shownBottom + ", pill " + p.pillTop);
                }
            }
        }
    }

    public static void main(String[] args) {
        everyKind();
        copying();
        pins();
        underMore();
        quickReactions();
        placement();
        System.out.println("MessageActionsTest: " + checks + " assertions passed");
    }
}
