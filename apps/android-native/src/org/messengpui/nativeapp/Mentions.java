package org.messengpui.nativeapp;

import java.text.Normalizer;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Locale;

/**
 * Matching names for "@" and keeping mention spans in step with the text, with no Android types so
 * a host test can drive it. A span is one inserted name. Positions count UTF-16 units, as Java
 * strings and the wire do. Nothing here changes what text is sent.
 */
final class Mentions {
    static final int MAX = 50, MAX_QUERY = 40, MAX_SHOWN = 5;
    /** The ID and name that stand for everyone in the chat. */
    static final String EVERYONE_ID = "", EVERYONE = "everyone";

    private Mentions() {}

    /** Someone who can be named: what this chat calls them, and another name they also answer to. */
    static final class Member {
        final String id, name, alias;

        Member(String id, String name, String alias) {
            this.id = id;
            this.name = name;
            this.alias = alias;
        }
    }

    /** One inserted name in the text. {@code label} is exactly what the text holds there. */
    static final class Span {
        final int start;
        final String id, label;

        Span(int start, String id, String label) {
            this.start = start;
            this.id = id;
            this.label = label;
        }

        int length() { return label.length(); }
        int end() { return start + label.length(); }
    }

    /** An "@" being typed: where it is, where the cursor is, and what follows the "@". */
    static final class Query {
        final int start, end;
        final String text;

        Query(int start, int end, String text) {
            this.start = start;
            this.end = end;
            this.text = text;
        }
    }

    static String label(Member member) { return "@" + member.name; }

    /**
     * The "@" the cursor is completing: one at the start of a word, on the cursor's line, not far
     * back and not part of a name already inserted. Null when there is none.
     */
    static Query query(CharSequence text, int cursor, List<Span> spans) {
        if (cursor < 1 || cursor > text.length()) return null;
        for (int at = cursor - 1; at >= 0 && cursor - at - 1 <= MAX_QUERY; at--) {
            char c = text.charAt(at);
            if (c == '\n') return null;
            if (c != '@') continue;
            if (at > 0 && !opensWord(text.charAt(at - 1))) return null;
            for (Span span : spans) if (at >= span.start && at < span.end()) return null;
            String typed = text.subSequence(at + 1, cursor).toString();
            if (!typed.isEmpty() && Character.isWhitespace(typed.charAt(0))) return null;
            return new Query(at, cursor, typed);
        }
        return null;
    }

    private static boolean opensWord(char before) {
        return Character.isWhitespace(before) || "([{\"'\u201C\u2018".indexOf(before) >= 0;
    }

    /** Lower case with accents removed. */
    static String fold(String value) {
        String split = Normalizer.normalize(value, Normalizer.Form.NFD).toLowerCase(Locale.ROOT);
        StringBuilder plain = new StringBuilder(split.length());
        for (int i = 0; i < split.length(); i++) {
            char c = split.charAt(i);
            int type = Character.getType(c);
            if (type == Character.NON_SPACING_MARK || type == Character.ENCLOSING_MARK) continue;
            plain.append(c == '\u0111' ? 'd' : c);
        }
        return plain.toString();
    }

    /** Whether any word of the name starts with what was typed. */
    static boolean matches(String name, String typed) {
        String all = fold(name), wanted = fold(typed);
        if (wanted.isEmpty()) return true;
        for (int i = 0; i < all.length(); i++) {
            boolean wordStart = i == 0 || !Character.isLetterOrDigit(all.charAt(i - 1));
            if (wordStart && all.startsWith(wanted, i)) return true;
        }
        return false;
    }

    static List<Member> matching(List<Member> members, String typed) {
        List<Member> found = new ArrayList<>();
        for (Member member : members) {
            if (found.size() == MAX_SHOWN) break;
            if (matches(member.name, typed) || matches(member.alias, typed)) found.add(member);
        }
        return found;
    }

    /**
     * The spans after one edit, as a {@code TextWatcher} reports it: {@code removed} units at
     * {@code start} of {@code before} became {@code added} units of {@code after}. A keyboard may
     * report a whole word for one typed letter, so the unchanged ends are left out first. A span
     * the change reaches into becomes plain text; one after it moves.
     */
    static List<Span> edited(List<Span> spans, CharSequence before, CharSequence after, int start,
            int removed, int added) {
        List<Span> kept = new ArrayList<>(spans.size());
        if (spans.isEmpty() || start < 0 || start + removed > before.length() || start + added > after.length()) {
            return kept;
        }
        int same = Math.min(removed, added), head = 0, tail = 0;
        while (head < same && before.charAt(start + head) == after.charAt(start + head)) head++;
        while (tail < same - head
                && before.charAt(start + removed - 1 - tail) == after.charAt(start + added - 1 - tail)) tail++;
        int from = start + head, to = start + removed - tail, shift = added - removed;
        for (Span span : spans) {
            if (from == to && added == removed) kept.add(span);
            else if (span.end() <= from) kept.add(span);
            else if (span.start >= to) kept.add(new Span(span.start + shift, span.id, span.label));
        }
        return valid(after, kept);
    }

    /** The spans whose names are still in the text, in order and without overlap. */
    static List<Span> valid(CharSequence text, List<Span> spans) {
        List<Span> sorted = new ArrayList<>(spans);
        Collections.sort(sorted, (a, b) -> Integer.compare(a.start, b.start));
        List<Span> found = new ArrayList<>(sorted.size());
        int end = 0;
        for (Span span : sorted) {
            if (found.size() == MAX) break;
            if (span.start < end || span.end() > text.length() || span.label.length() < 2
                    || span.label.charAt(0) != '@'
                    || !text.subSequence(span.start, span.end()).toString().equals(span.label)) continue;
            found.add(span);
            end = span.end();
        }
        return found;
    }

    /** One ID per span, empty for everyone. */
    static String[] ids(List<Span> spans) {
        String[] ids = new String[spans.size()];
        for (int i = 0; i < ids.length; i++) ids[i] = spans.get(i).id;
        return ids;
    }

    /** Offset and length of each span. */
    static int[] pairs(List<Span> spans) {
        int[] pairs = new int[spans.size() * 2];
        for (int i = 0; i < spans.size(); i++) {
            pairs[2 * i] = spans.get(i).start;
            pairs[2 * i + 1] = spans.get(i).length();
        }
        return pairs;
    }

    /** The spans as a draft keeps them: {@code start,length,id} joined by semicolons. */
    static String encode(List<Span> spans) {
        StringBuilder value = new StringBuilder();
        for (Span span : spans) {
            if (value.length() > 0) value.append(';');
            value.append(span.start).append(',').append(span.length()).append(',').append(span.id);
        }
        return value.toString();
    }

    /** The saved spans that still fit the saved text. Anything else is left as plain text. */
    static List<Span> decode(String encoded, String text) {
        List<Span> found = new ArrayList<>();
        if (encoded == null || encoded.isEmpty()) return found;
        for (String one : encoded.split(";", MAX + 1)) {
            String[] parts = one.split(",", -1);
            if (parts.length != 3 || !parts[2].matches("[0-9]{0,20}")) continue;
            try {
                int start = Integer.parseInt(parts[0]), length = Integer.parseInt(parts[1]);
                if (start < 0 || length < 2 || length > text.length() - start) continue;
                found.add(new Span(start, parts[2], text.substring(start, start + length)));
            } catch (NumberFormatException damaged) { /* Plain text. */ }
        }
        return valid(text, found);
    }
}
