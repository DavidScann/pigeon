package org.messengpui.nativeapp;

import java.text.Normalizer;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/**
 * Where a search's words stand in a text, by the rules of {@code inbox_match.rs}, which decides what is
 * found. This only marks it. No Android types.
 */
final class SearchWords {
    /** More text than this before the first match is cut, so that the match is on screen. */
    private static final int LEAD = 60, KEPT = 24;

    private static final class Word {
        final String folded, accented;
        final boolean begins;

        Word(String text, boolean quoted) {
            String lower = text.toLowerCase(Locale.ROOT);
            folded = new Folded(text).text;
            accented = folded.equals(lower) ? null : Normalizer.normalize(lower, Normalizer.Form.NFC);
            boolean plain = !quoted && folded.length() <= 2;
            for (int i = 0; plain && i < folded.length(); i++) {
                char c = folded.charAt(i);
                plain = c >= 'a' && c <= 'z' || c >= '0' && c <= '9';
            }
            begins = plain;
        }
    }

    /** Lower case without accents, and where each letter came from. */
    private static final class Folded {
        final String text;
        final int[] from;

        Folded(String original) {
            StringBuilder out = new StringBuilder(original.length());
            int[] at = new int[original.length() + 1];
            for (int i = 0; i < original.length(); i++) {
                char c = Character.toLowerCase(original.charAt(i));
                if (c >= 0x300 && c <= 0x36f) continue;
                if (c >= 0xc0 && c < 0x250 || c >= 0x1e00 && c < 0x1f00) c = bare(c);
                else if (c == '\u03c2') c = '\u03c3';
                at[out.length()] = i;
                out.append(c);
            }
            at[out.length()] = original.length();
            text = out.toString();
            from = at;
        }

        private static char bare(char c) {
            switch (c) {
                case '\u0111': return 'd';
                case '\u00f8': return 'o';
                case '\u0142': return 'l';
                case '\u0131': return 'i';
                case '\u0127': return 'h';
                case '\u0167': return 't';
                default:
            }
            char first = Normalizer.normalize(String.valueOf(c), Normalizer.Form.NFD).charAt(0);
            return first >= 'a' && first <= 'z' ? first : c;
        }
    }

    private final List<Word> words = new ArrayList<>();

    SearchWords(String query) {
        int at = 0, end = query.length();
        while (at < end) {
            char c = query.charAt(at);
            if (Character.isWhitespace(c)) { at++; continue; }
            int stop = at;
            if (quote(c)) {
                stop++;
                while (stop < end && !quote(query.charAt(stop))) stop++;
                String phrase = query.substring(at + 1, stop).trim();
                if (!phrase.isEmpty()) words.add(new Word(phrase, true));
                at = Math.min(end, stop + 1);
            } else {
                while (stop < end && !Character.isWhitespace(query.charAt(stop))) stop++;
                words.add(new Word(query.substring(at, stop), false));
                at = stop;
            }
        }
    }

    private static boolean quote(char c) { return c == '"' || c == '\u201c' || c == '\u201d'; }

    /** Pairs of start and end, in order and apart. Empty when nothing is to be marked. */
    int[] in(String text) {
        boolean[] lit = new boolean[text.length()];
        Folded folded = new Folded(text);
        for (Word word : words) {
            if (word.folded.isEmpty()) continue;
            for (int at = folded.text.indexOf(word.folded); at >= 0; at = folded.text.indexOf(word.folded, at + 1)) {
                if (word.begins && at > 0 && Character.isLetterOrDigit(folded.text.charAt(at - 1))) continue;
                int from = folded.from[at], to = folded.from[at + word.folded.length()];
                if (word.accented != null && !Normalizer.normalize(text.substring(from, to), Normalizer.Form.NFC)
                        .toLowerCase(Locale.ROOT).equals(word.accented)) continue;
                for (int i = from; i < to; i++) lit[i] = true;
            }
        }
        List<Integer> out = new ArrayList<>();
        for (int i = 0; i < lit.length; i++) {
            if (lit[i] && (i == 0 || !lit[i - 1])) out.add(i);
            if (lit[i] && (i + 1 == lit.length || !lit[i + 1])) out.add(i + 1);
        }
        int[] pairs = new int[out.size()];
        for (int i = 0; i < pairs.length; i++) pairs[i] = out.get(i);
        return pairs;
    }

    /** The text on one line, or from shortly before its first match when that is far in. */
    String excerpt(String text) {
        String line = text.replace('\n', ' ');
        int[] found = in(line);
        if (found.length == 0 || found[0] <= LEAD) return line;
        int cut = found[0] - KEPT;
        int space = line.indexOf(' ', cut);
        if (space >= 0 && space < found[0]) cut = space + 1;
        else if (Character.isLowSurrogate(line.charAt(cut))) cut++;
        return "\u2026" + line.substring(cut);
    }
}
