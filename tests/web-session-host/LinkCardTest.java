package org.messengpui.nativeapp;

public final class LinkCardTest {
    private static LinkCard card(String title, String url, boolean shared, int count) {
        return new LinkCard(title, "", url, url.isEmpty() ? "" : "example.org", shared, count, false);
    }

    private static void same(Object expected, Object actual) {
        if (!expected.equals(actual)) throw new AssertionError("expected " + expected + " but was " + actual);
    }

    public static void main(String[] args) {
        same("Title", card("Title", "", false, 1).label());
        same("Link", card("", "https://example.org/a", false, 1).label());
        same("Shared post", card("", "", true, 1).label());
        same("", card("t", "", false, 1).more());
        same("+2", card("t", "", false, 3).more());

        same(true, card("t", "https://example.org/", false, 1).openable());
        same(true, card("t", "http://example.org/", false, 1).openable());
        for (String url : new String[]{"", "fb://post/1", "intent://x", "javascript:x", "mailto:a@example.org"})
            same(false, card("t", url, false, 1).openable());
        // Without a host there is nothing to show beside the address, so it does not open.
        same(false, new LinkCard("t", "", "https://example.org/", "", false, 1, false).openable());

        LinkCard link = card("Title", "https://example.org/a", false, 1);
        same("https://example.org/a", link.asText(""));
        same("words\nhttps://example.org/a", link.asText("words"));
        same("see Example.org/a now", link.asText("see Example.org/a now"));
        same("Title", card("Title", "", true, 1).asText(""));
        same("words", card("Title", "", true, 1).asText("words"));

        same("Shared post. Title. Sub. example.org. 1 more. Tap to open",
                new LinkCard("Title", "Sub", "https://example.org/", "example.org", true, 2, true).describe());
        same("Link. Title", card("Title", "", false, 1).describe());
        same("", new LinkCard(null, null, null, null, false, 1, false).title);

        NativeInbox.Message row = new NativeInbox.Message("m", "42", "8", "", 1);
        row.card = link;
        same("Title", row.display());
        row.mentions = new int[]{0, 1};
        NativeInbox.Message copy = row.with(null, row.activity);
        same(true, copy.card == link && copy.mentions == row.mentions);
        NativeInbox.Message text = new NativeInbox.Message("n", "42", "8", "words", 1);
        text.card = link;
        same("words", text.display());
        System.out.println("LinkCardTest passed");
    }
}
