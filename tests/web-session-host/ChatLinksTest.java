package org.messengpui.nativeapp;

public final class ChatLinksTest {
    private static int assertions;

    private static void check(boolean value, String what) {
        assertions++;
        if (!value) throw new AssertionError(what);
    }

    /** Brackets mark the digits. */
    private static boolean alone(String text) {
        int start = text.indexOf('['), end = text.indexOf(']') - 1;
        return ChatLinks.alone(text.replace("[", "").replace("]", ""), start, end);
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
        for (String text : new String[]{"5550100", "call 555-0100 now", "+1 (202) 555-0100", "tel 020.7946.0000"}) {
            check(ChatLinks.phoneable(text), "can hold a number: " + text);
        }
        for (String text : new String[]{"", "555-010", "12:30 to 14:45", "room 12, floor 3456", "1 of 2, 3 of 4",
                "x".repeat(ChatLinks.PHONE_TEXT) + " 5550100"}) {
            check(!ChatLinks.phoneable(text), "holds no number: " + text.length());
        }
        for (String url : new String[]{"tel:5550100", "tel:+12025550100"}) {
            check(ChatLinks.dialable(url), "dials " + url);
        }
        for (String url : new String[]{null, "", "tel:", "tel:+", "tel:*%2300", "tel:*100#", "tel:555;ext=1",
                "tel:555-0100", "sms:5550100", "https://5550100", "TEL:5550100"}) {
            check(!ChatLinks.dialable(url), "never dials " + url);
        }
        for (String text : new String[]{"[5550100]", "call [555-0100].", "([+12025550100])", "[5550100], or later", "now:[5550100]",
                "at [5550100]..."}) {
            check(alone(text), "a number: " + text);
        }
        for (String text : new String[]{"[1000000046].jpg", "IMG_[20261223]", "scan-[5550100]", "a[5550100]", "[5550100]b",
                "#[5550100]", "id=[5550100]", "[5550100]@example", "[5550100]_2", "x.[5550100]", "[5550100]/2"}) {
            check(!alone(text), "no number: " + text);
        }
        System.out.println("ChatLinksTest: " + assertions + " assertions passed");
    }
}
