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

        // A history row shows the saved contact name, and the numeric ID only when none is known.
        NativeInbox.Message named = new NativeInbox.Message("m", "t", "200", "b", 5L, null, null, null, false, -1,
                "Ada Synthetic");
        eq("Ada Synthetic", named.sender());
        eq("s", plain.sender());
        eq("200", new NativeInbox.Message("m", "t", "200", "b", 5L, null, null, null, false, -1, "  ").sender());
        eq("Ada Synthetic", named.with(null, NativeInbox.Activity.EMPTY).sender());
        NativeInbox.Message sealed = new NativeInbox.Message("1", "1", "8", "Dinner\n   tonight?", 1_000L,
                null, null, "Team", true, 2, "Ada", true, NativeInbox.KIND_TEXT, true, false, null);
        eq("Ada: Dinner tonight? · Edited", NativeWebInbox.preview(sealed, false));
        eq("You: Dinner tonight? · Edited", NativeWebInbox.preview(sealed, true));
        NativeInbox.Message unsent = new NativeInbox.Message("1", "1", "8", "hidden", 1_000L,
                null, null, "Team", true, 2, "Ada", true, NativeInbox.KIND_TEXT, true, true, null);
        eq("Message unsent", NativeWebInbox.preview(unsent, false));
        NativeInbox.Message photo = new NativeInbox.Message("1", "1", "8", "Day 1", 1_000L,
                null, null, "Ada", true, 2, "Ada", true, NativeInbox.KIND_IMAGE, false, false, null);
        eq("📷 Photo Day 1", NativeWebInbox.preview(photo, false));
        eq("You: 📷 Photo Day 1", NativeWebInbox.preview(photo, true));
        if (!sealed.with(null, NativeInbox.Activity.EMPTY).hasMessages) throw new AssertionError("flag lost by with()");
        System.out.println("WebInboxTextTest ok");
    }
}
