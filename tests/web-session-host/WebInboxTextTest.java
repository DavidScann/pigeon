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

        // Encrypted rows say so and never carry anything resembling content.
        eq("Encrypted · not readable yet", NativeWebInbox.subtitle(thread("1", null, true, -1), null));
        eq("Encrypted · not readable yet · 3 unread · Today",
                NativeWebInbox.subtitle(thread("1", null, true, 3), "Today"));
        eq("Open to read saved messages", NativeWebInbox.subtitle(thread("2", "A", false, 0), ""));
        eq("Open to read saved messages · 1 unread", NativeWebInbox.subtitle(thread("2", "A", false, 1), null));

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
        // An encrypted thread with saved messages is readable, says so, and opens like a plain thread.
        NativeInbox.Message sealedWithText = new NativeInbox.Message("1", "1", "1", "", 1_000L, null, null, "Sealed", true, 2,
                null, true);
        NativeInbox.Message sealedEmpty = thread("1", "Sealed", true, 2);
        if (!NativeWebInbox.readable(sealedWithText) || NativeWebInbox.readable(sealedEmpty)) throw new AssertionError("readable");
        if (!NativeWebInbox.readable(thread("2", "Plain", false, 0))) throw new AssertionError("plain readable");
        eq("End-to-end encrypted", NativeWebInbox.subtitle(new NativeInbox.Message("1", "1", "1", "", 1_000L, null, null,
                "Sealed", true, -1, null, true), null));
        eq("End-to-end encrypted · 2 unread · Today", NativeWebInbox.subtitle(sealedWithText, "Today"));
        eq("Encrypted · not readable yet · 2 unread", NativeWebInbox.subtitle(sealedEmpty, null));
        if (!sealedWithText.with(null, NativeInbox.Activity.EMPTY).hasMessages) throw new AssertionError("flag lost by with()");
        System.out.println("WebInboxTextTest ok");
    }
}
