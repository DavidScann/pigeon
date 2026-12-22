package org.messengpui.nativeapp;

public final class ChatLinksTest {
    private static int assertions;

    private static void check(boolean value, String what) {
        assertions++;
        if (!value) throw new AssertionError(what);
    }

    public static void main(String[] args) {
        for (String text : new String[]{"see example.com", "https://localhost/a", "a@example.com", "x http://[::1]/"}) {
            check(ChatLinks.possible(text), "can hold an address: " + text);
        }
        for (String text : new String[]{"", ".", "a.", ".b", "Wait... what", "Done. Next", "a @ b", "Note: this", "10:30"}) {
            check(!ChatLinks.possible(text), "holds none: " + text);
        }
        for (String url : new String[]{"http://example.com", "HTTPS://example.com", "mailto:a@example.com"}) {
            check(ChatLinks.allowed(url), "opens " + url);
        }
        for (String url : new String[]{null, "", "intent://x#Intent;end", "file:///data", "content://x", "javascript:1",
                "tel:123", "ftp://example.com", "fb-messenger://threads", "httpsx://a"}) {
            check(!ChatLinks.allowed(url), "never opens " + url);
        }
        System.out.println("ChatLinksTest: " + assertions + " assertions passed");
    }
}
