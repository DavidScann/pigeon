package org.messengpui.nativeapp;

/** Which links from outside are read, and that nothing but a name or a number comes out of one. */
public final class IncomingLinkTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static void number(String link, String web) {
        IncomingLink found = IncomingLink.parse(link);
        check(found != null && "1234567".equals(found.thread) && web.equals(found.web), "a chat: " + link);
    }

    private static void refused(String link) {
        check(IncomingLink.parse(link) == null, "refused: " + link);
    }

    public static void main(String[] args) {
        number("https://m.me/1234567", "https://m.me/1234567");
        number("http://m.me/1234567/", "https://m.me/1234567");
        number("https://messenger.com/t/1234567", "https://www.messenger.com/t/1234567");
        number("https://www.messenger.com/t/1234567/", "https://www.messenger.com/t/1234567");
        number("https://facebook.com/messages/t/1234567", "https://www.facebook.com/messages/t/1234567");
        number("https://www.facebook.com/messages/t/1234567", "https://www.facebook.com/messages/t/1234567");
        number("https://m.facebook.com/messages/t/1234567", "https://www.facebook.com/messages/t/1234567");
        number("fb-messenger://user/1234567", "https://www.facebook.com/messages/t/1234567");
        number("fb-messenger://user-thread/1234567", "https://www.facebook.com/messages/t/1234567");
        number("fb-messenger://thread/1234567", "https://www.facebook.com/messages/t/1234567");

        // A query or fragment is dropped, so a link carries no text, no confirmation and no account.
        number("https://m.me/1234567?text=hello&send=1", "https://m.me/1234567");
        number("fb-messenger://user/1234567?text=hello", "https://www.facebook.com/messages/t/1234567");
        number("https://m.me/1234567#t=2", "https://m.me/1234567");

        IncomingLink name = IncomingLink.parse("https://m.me/sample.page?ref=x");
        check(name != null && name.thread == null && "https://m.me/sample.page".equals(name.web), "a username");
        check("sample.page".equals(name.username), "an m.me username is matched against saved contacts");
        check("Sample.Page".equals(IncomingLink.parse("http://m.me/Sample.Page/#x").username), "as it was written");
        check(IncomingLink.parse("https://m.me/1234567").username == null, "a number is not a username");
        for (String other : new String[] {"https://messenger.com/t/sample.page",
                "https://facebook.com/messages/t/sample.page", "fb-messenger://user/sample.page"}) {
            IncomingLink browsed = IncomingLink.parse(other);
            check(browsed != null && browsed.username == null && browsed.thread == null, "only m.me: " + other);
        }
        check(IncomingLink.parse("https://m.me/123456789012345678901") == null, "too long for a number, no letter");

        refused(null);
        refused("");
        refused("m.me/1234567");
        refused("https:m.me/1234567");
        refused("HTTPS://m.me/1234567");
        refused("intent://m.me/1234567");
        refused("content://m.me/1234567");
        refused("https://M.me/1234567");
        refused("https://m.me.example.org/1234567");
        refused("https://example.org/m.me/1234567");
        refused("https://m.me@example.org/1234567");
        refused("https://user@m.me/1234567");
        refused("https://m.me:443/1234567");
        refused("https://m.me\\@example.org/1234567");
        refused("https://faceboo\u212a.com/messages/t/1234567");
        refused("https://www.m.me/1234567");
        refused("https://m.me");
        refused("https://m.me/");
        refused("https://m.me//1234567");
        refused("https://m.me/1234567/extra");
        refused("https://m.me/..");
        refused("https://m.me/%31%32");
        refused("https://m.me/a b");
        refused("https://m.me/\u0661\u0662");
        refused("https://messenger.com/1234567");
        refused("https://messenger.com/e2ee/t/1234567");
        // A name that only ends like an allowed host.
        refused("https://notfacebook.com/messages/t/1234567");
        refused("https://evil.m.me/1234567");
        refused("https://notmessenger.com/t/1234567");
        refused("https://facebook.com/1234567");
        refused("https://facebook.com/messages/1234567");
        refused("https://facebook.com/messages/t/../1234567");
        refused("fb-messenger://compose/1234567");
        refused("fb-messenger://1234567");
        refused("fb-messenger://share?link=x");
        StringBuilder huge = new StringBuilder("https://m.me/1234567?");
        while (huge.length() <= IncomingLink.MAX_LENGTH) huge.append('x');
        refused(huge.toString());
        System.out.println("PASS " + checks + " incoming link assertions.");
    }
}
