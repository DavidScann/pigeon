package org.messengpui.nativeapp;

/** Pure row text for the read-only web inbox. Synthetic IDs only. */
public final class WebInboxTextTest {
    private static NativeInbox.Message thread(String id, String name, boolean encrypted, int unread) {
        return new NativeInbox.Message(id, id, id, "", 1_000L, null, null, name, encrypted, unread);
    }

    private static void eq(String expected, String actual) {
        if (!expected.equals(actual)) throw new AssertionError("expected [" + expected + "] got [" + actual + "]");
    }

    public static void main(String[] args) {
        // A saved name wins. A missing or blank name falls back to the conversation ID.
        eq("Team", NativeWebInbox.title(thread("100", "Team", false, -1)));
        eq("100", NativeWebInbox.title(thread("100", null, false, -1)));
        eq("100", NativeWebInbox.title(thread("100", "   ", false, -1)));

        eq(NativeWebInbox.EMPTY, NativeWebInbox.preview(thread("1", null, true, -1), false));
        eq(NativeWebInbox.EMPTY, NativeWebInbox.preview(thread("2", "Team", false, 0), false));

        // Thread rows keep their metadata when local state is applied, and a plain message has none.
        NativeInbox.Message kept = thread("3", "Kept", true, 2).with(null, NativeInbox.Activity.EMPTY);
        if (!kept.encrypted || kept.unread != 2 || !"Kept".equals(kept.title)) throw new AssertionError("metadata lost");
        NativeInbox.Message plain = new NativeInbox.Message("m", "t", "s", "b", 5L);
        if (plain.title != null || plain.encrypted || plain.unread != -1) throw new AssertionError("defaults");

        // A history row shows the saved contact name, and never the account number when none is known.
        NativeInbox.Message named = new NativeInbox.Message("m", "t", "200", "b", 5L, null, null, null, false, -1,
                "Ada Synthetic");
        eq("Ada Synthetic", named.sender());
        eq("Facebook user", new NativeInbox.Reaction("24", " ", "👍").who("7"));
        eq("You", new NativeInbox.Reaction("7", null, "👍").who("7"));
        eq("s", plain.sender());
        eq("Facebook user", new NativeInbox.Message("m", "t", "200", "b", 5L, null, null, null, false, -1, "  ").sender());
        eq("Ada Synthetic", named.with(null, NativeInbox.Activity.EMPTY).sender());
        NativeInbox.Message sealed = new NativeInbox.Message("1", "1", "8", "Dinner\n   tonight?", 1_000L,
                null, null, "Team", true, 1, "Ada", true, NativeInbox.KIND_TEXT, true, false, null);
        eq("Ada: Dinner tonight? · Edited", NativeWebInbox.preview(sealed, false));
        eq("You: Dinner tonight? · Edited", NativeWebInbox.preview(sealed, true));
        NativeInbox.Message liked = new NativeInbox.Message("1", "1", "7", "Dinner?", 1_000L,
                null, null, "Ada", true, 0, "Me", true, NativeInbox.KIND_TEXT, false, false, null);
        liked.reacted = new String[] {"😆", "Ada", "0"};
        eq("Reacted 😆 to your message", NativeWebInbox.preview(liked, true));
        liked.reacted = new String[] {"😆", "Bo", Integer.toString(NativeInbox.KIND_IMAGE)};
        eq("Bo reacted 😆 to your photo", NativeWebInbox.preview(liked.with(null, NativeInbox.Activity.EMPTY), true));
        for (int unread : new int[] {2, 99, 100}) {
            NativeInbox.Message many = new NativeInbox.Message("1", "1", "8", "Dinner?", 1_000L,
                    null, null, "Team", true, unread, "Ada", true, NativeInbox.KIND_TEXT, false, false, null);
            eq((unread == 100 ? "99+" : unread) + " new messages", NativeWebInbox.preview(many, false));
            eq("You: Dinner?", NativeWebInbox.preview(many, true));
        }
        NativeInbox.Message unsent = new NativeInbox.Message("1", "1", "8", "hidden", 1_000L,
                null, null, "Team", true, 1, "Ada", true, NativeInbox.KIND_TEXT, true, true, null);
        eq("Ada unsent a message", NativeWebInbox.preview(unsent, false));
        eq("You unsent a message", NativeWebInbox.preview(unsent, true));
        eq("Message unsent", new NativeInbox.Message("1", "1", "8", "", 1_000L, null, null, "Team", true, 2, null,
                true, NativeInbox.KIND_TEXT, false, true, null).unsentNotice(false));
        eq("Ada sent a photo.", NativeWebInbox.preview(bare(NativeInbox.KIND_IMAGE, "Team"), false));
        eq("You sent a voice message.", NativeWebInbox.preview(bare(NativeInbox.KIND_VOICE, "Team"), true));
        // Named in a chat of two as well, unless nobody knows the name.
        eq("Ada sent a sticker.", NativeWebInbox.preview(bare(NativeInbox.KIND_STICKER, "Ada"), false));
        eq("Sent a sticker.", NativeWebInbox.preview(new NativeInbox.Message("1", "1", "8", "", 1_000L, null, null,
                "Ada", true, 1, null, true, NativeInbox.KIND_STICKER, false, false, null), false));
        eq("You sent a GIF.", NativeWebInbox.preview(bare(NativeInbox.KIND_GIF, "Team"), true));
        eq("Ada sent a GIF.", NativeWebInbox.preview(
                bare(NativeInbox.KIND_GIF, "Team").with(null, NativeInbox.Activity.EMPTY), false));
        // Everything but its words treats it as the video it is.
        if (bare(NativeInbox.KIND_GIF, "Team").kind != NativeInbox.KIND_VIDEO) throw new AssertionError("a GIF is a video");
        eq("Ada sent a file.", NativeWebInbox.preview(bare(NativeInbox.KIND_DOCUMENT, "Ada"), false));
        eq("🎵 Audio", NativeWebInbox.preview(bare(NativeInbox.KIND_AUDIO, "Ada"), false));
        NativeInbox.Message photo = new NativeInbox.Message("1", "1", "8", "Day 1", 1_000L,
                null, null, "Ada", true, 1, "Ada", true, NativeInbox.KIND_IMAGE, false, false, null);
        eq("📷 Photo Day 1", NativeWebInbox.preview(photo, false));
        eq("You: 📷 Photo Day 1", NativeWebInbox.preview(photo, true));
        // A message known only by its type says what came, in the list and in the chat.
        String[] lines = {
            "Sent a view-once photo or video. Open Messenger to see it.",
            "Shared a location. Open Messenger to see it.",
            "Shared a live location. Open Messenger to see it.",
            "Shared contact details. Open Messenger to see them.",
            "Created a poll. Open Messenger to see it.",
            "Sent a group invite. Open Messenger to see it.",
            "Sent a photo or video. Open Messenger to see it.",
        };
        for (int i = 0; i < lines.length; i++) {
            int kind = NativeInbox.KIND_VIEW_ONCE + i;
            if (!NativeInbox.Message.unshown(kind)) throw new AssertionError("unshown " + kind);
            eq(lines[i], bare(kind, "Ada").display());
            // The list has Messenger's own words for a location.
            if (kind == NativeInbox.KIND_LOCATION || kind == NativeInbox.KIND_LIVE_LOCATION) {
                String thing = kind == NativeInbox.KIND_LOCATION ? "a location." : "a live location.";
                eq("Ada sent " + thing, NativeWebInbox.preview(bare(kind, "Ada"), false));
                eq("Ada sent " + thing, NativeWebInbox.preview(bare(kind, "Team"), false));
                eq("You sent " + thing, NativeWebInbox.preview(bare(kind, "Team"), true));
                continue;
            }
            eq(lines[i], NativeWebInbox.preview(bare(kind, "Ada"), false));
            eq("Ada: " + lines[i], NativeWebInbox.preview(bare(kind, "Team"), false));
            eq("You: " + lines[i], NativeWebInbox.preview(bare(kind, "Team"), true));
        }
        for (int kind = NativeInbox.KIND_TEXT; kind <= NativeInbox.KIND_EVENT; kind++) {
            if (NativeInbox.Message.unshown(kind)) throw new AssertionError("shown kind " + kind);
        }
        if (NativeInbox.Message.unshown(NativeInbox.KIND_CAMERA + 1)) throw new AssertionError("unknown code");
        if (!sealed.with(null, NativeInbox.Activity.EMPTY).hasMessages) throw new AssertionError("flag lost by with()");
        // Who types: nobody is named in a one-to-one, and a group names at most two.
        eq("Typing…", NativeWebInbox.typing(new String[0]));
        eq("Ada is typing…", NativeWebInbox.typing(new String[] {"Ada"}));
        eq("Someone is typing…", NativeWebInbox.typing(new String[] {""}));
        eq("Ada and Grace are typing…", NativeWebInbox.typing(new String[] {"Ada", "Grace"}));
        eq("2 people are typing…", NativeWebInbox.typing(new String[] {"Ada", ""}));
        eq("3 people are typing…", NativeWebInbox.typing(new String[] {"Ada", "Grace", "Edsger"}));
        System.out.println("WebInboxTextTest ok");
    }

    private static NativeInbox.Message bare(int kind, String title) {
        return new NativeInbox.Message("1", "1", "8", "", 1_000L,
                null, null, title, true, 1, "Ada", true, kind, false, false, null);
    }
}
