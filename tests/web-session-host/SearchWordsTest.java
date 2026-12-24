package org.messengpui.nativeapp;

/** What a search marks. The cases are those of inbox_match.rs. Synthetic data. */
public final class SearchWordsTest {
    private static void marked(String query, String text, String expected) {
        StringBuilder out = new StringBuilder();
        int[] pairs = new SearchWords(query).in(text);
        for (int i = 0; i < pairs.length; i += 2)
            out.append(i == 0 ? "" : "|").append(text, pairs[i], pairs[i + 1]);
        if (!expected.contentEquals(out)) throw new AssertionError(query + " in " + text + ": " + out);
    }

    public static void main(String[] args) {
        marked("pho bo", "B\u00f2 vi\u00ean v\u00e0 PH\u1ede", "B\u00f2|PH\u1ede");
        marked("ph\u1edf", "ph\u1edf pho", "ph\u1edf");
        marked("ph\u1edf", "pho\u031b\u0309 nha", "pho\u031b\u0309");
        marked("duong", "Th\u00e1i D\u01b0\u01a1ng", "D\u01b0\u01a1ng");
        marked("dung", "\u0111\u00fang r\u1ed3i", "\u0111\u00fang");
        marked("\"good morning\" sam", "Sam: Good Morning, good", "Sam|Good Morning");
        marked("\u201cgood mor", "good morning", "good mor");
        marked("an", "sang \u0111i \u0103n", "\u0103n");
        marked("ball", "football", "ball");
        marked("aba", "ababa", "ababa");
        marked("a\"b", "xa\"b", "a\"b");
        marked("\"", "a \" b", "");
        marked("none", "text", "");
        StringBuilder far = new StringBuilder();
        for (int i = 0; i < 30; i++) far.append("word ");
        String cut = new SearchWords("needle").excerpt(far + "the\nneedle");
        if (!cut.startsWith("\u2026word ") || !cut.endsWith("the needle") || cut.length() > 45) throw new AssertionError(cut);
        if (!"a\u00a0b".equals(new SearchWords("x").excerpt("a\u00a0b"))) throw new AssertionError("left alone");
        System.out.println("SearchWordsTest passed");
    }
}
