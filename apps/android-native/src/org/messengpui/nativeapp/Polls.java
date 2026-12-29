package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.TreeSet;

/** A poll as a history row carries it, and what may be voted or created. No Android types. */
final class Polls {
    /** The same caps as {@code gateway/polls.rs}. Characters are code points. */
    static final int MIN_OPTIONS = 2, MAX_OPTIONS = 100, MAX_QUESTION = 200, MAX_OPTION = 100,
            MAX_SELECTED = 100;

    private Polls() {}

    static final class Choice {
        final long id;
        final String text;
        /** Whether the account voted for it, as the server's rows say. */
        final boolean mine;
        final int votes;
        /** Some of the voters, "You" first. There can be fewer names than votes. */
        final List<String> voters;
        /** Who they are, in the same order. */
        final List<String> voterIds;

        private Choice(long id, String text, boolean mine, int votes, List<String> voters, List<String> voterIds) {
            this.voterIds = voterIds;
            this.id = id;
            this.text = text;
            this.mine = mine;
            this.votes = votes;
            this.voters = voters;
        }
    }

    static final class Poll {
        final long id;
        /** Empty while the question is not known. */
        final String question;
        /** In creation order. */
        final List<Choice> choices;

        private Poll(long id, String question, List<Choice> choices) {
            this.id = id;
            this.question = question;
            this.choices = choices;
        }

        String title() { return question.isEmpty() ? "Poll" : question; }

        /** The account's own choices. */
        Set<Long> mine() {
            Set<Long> out = new HashSet<>();
            for (Choice choice : choices) if (choice.mine) out.add(choice.id);
            return out;
        }

        /** All votes together. */
        int votes() {
            int all = 0;
            for (Choice choice : choices) all += choice.votes;
            return all;
        }

        /** The votes of the leading choice. */
        int most() {
            int most = 0;
            for (Choice choice : choices) most = Math.max(most, choice.votes);
            return most;
        }
    }

    /**
     * {@code [poll, question, then for each option: id, text, "1" when voted by the account, votes,
     * the number of names, the names, as many IDs]}. Null when there is nothing that can be shown.
     */
    static Poll parse(String[] row) {
        if (row == null || row.length < 2 || row[1] == null) return null;
        try {
            long id = Long.parseLong(row[0]);
            List<Choice> choices = new ArrayList<>();
            int at = 2;
            while (at < row.length) {
                if (row.length - at < 5 || row[at + 1] == null) return null;
                long option = Long.parseLong(row[at]);
                int votes = Integer.parseInt(row[at + 3]);
                int names = Integer.parseInt(row[at + 4]);
                if (option <= 0 || votes < 0 || names < 0 || names > (row.length - at - 5) / 2) return null;
                List<String> voters = new ArrayList<>(names);
                for (int i = 0; i < names; i++) voters.add(row[at + 5 + i]);
                List<String> ids = new ArrayList<>(names);
                for (int i = 0; i < names; i++) ids.add(row[at + 5 + names + i]);
                choices.add(new Choice(option, row[at + 1], "1".equals(row[at + 2]), votes,
                        Collections.unmodifiableList(voters), Collections.unmodifiableList(ids)));
                at += 5 + 2 * names;
            }
            return id <= 0 || choices.isEmpty() ? null
                    : new Poll(id, row[1], Collections.unmodifiableList(choices));
        } catch (NumberFormatException malformed) {
            return null;
        }
    }

    /** Options a card shows before it is unfolded. */
    static final int SHORT = 5;

    /** Whether a card leaves some options out. One alone is not worth a button. */
    static boolean folds(Poll poll) { return poll.choices.size() > SHORT + 1; }

    /** The options of a folded card, in their order: the marked ones first of all, then those that lead. */
    static List<Choice> leading(Poll poll, Set<Long> marked) {
        List<Choice> ranked = new ArrayList<>(poll.choices);
        // The sort is stable, so among equals the earlier option stays.
        ranked.sort((a, b) -> {
            // The vote that counts stays too, so that a mark can be taken back and set again.
            int by = Boolean.compare(b.mine || marked.contains(b.id), a.mine || marked.contains(a.id));
            return by != 0 ? by : Integer.compare(b.votes, a.votes);
        });
        Set<Choice> kept = new HashSet<>(ranked.subList(0, Math.min(SHORT, ranked.size())));
        List<Choice> out = new ArrayList<>();
        for (Choice choice : poll.choices) if (kept.contains(choice)) out.add(choice);
        return out;
    }

    static String count(int votes) { return votes == 1 ? "1 vote" : votes + " votes"; }

    /** The length of a choice's bar, out of 1000, against the leading choice. */
    static int share(int votes, int most) {
        return most <= 0 ? 0 : (int) (Math.min(votes, most) * 1000L / most);
    }

    /** A vote is worth sending only when it differs from what the server shows. */
    static boolean canVote(Poll poll, Set<Long> selection) {
        return selection.size() <= MAX_SELECTED && !selection.equals(poll.mine());
    }

    static long[] ids(Set<Long> selection) {
        long[] out = new long[selection.size()];
        int at = 0;
        for (long id : new TreeSet<>(selection)) out[at++] = id;
        return out;
    }

    private static boolean blank(int c) { return Character.isWhitespace(c) || Character.isSpaceChar(c) || c == 0x85; }

    static String trim(String text) {
        int from = 0, to = text.length();
        while (from < to && blank(text.charAt(from))) from++;
        while (to > from && blank(text.charAt(to - 1))) to--;
        return text.substring(from, to);
    }

    /** The options as they would be sent: trimmed, with the empty fields left out. */
    static List<String> filled(List<String> options) {
        List<String> out = new ArrayList<>();
        for (String option : options) {
            String text = trim(option);
            if (!text.isEmpty()) out.add(text);
        }
        return out;
    }

    private static boolean fits(String text, int limit) {
        if (text.codePointCount(0, text.length()) > limit) return false;
        for (int i = 0; i < text.length(); i++) if (Character.isISOControl(text.charAt(i))) return false;
        return true;
    }

    /** Why this option cannot be added to the poll, or null. The limits are those of a new poll. */
    static String optionProblem(Poll poll, String text) {
        String option = trim(text);
        if (poll.choices.size() >= MAX_OPTIONS) return "Use at most " + MAX_OPTIONS + " options.";
        if (option.isEmpty()) return "Enter an option.";
        if (!fits(option, MAX_OPTION)) return "Keep each option to one line of " + MAX_OPTION + " characters.";
        for (Choice choice : poll.choices) {
            if (trim(choice.text).equals(option)) return "Each option must be different.";
        }
        return null;
    }

    /** Why a new poll cannot be sent, or null. Empty option fields do not count. */
    static String problem(String question, List<String> options) {
        String asked = trim(question);
        if (asked.isEmpty()) return "Enter a question.";
        if (!fits(asked, MAX_QUESTION)) return "Keep the question to one line of " + MAX_QUESTION + " characters.";
        List<String> filled = filled(options);
        if (filled.size() < MIN_OPTIONS) return "Enter at least " + MIN_OPTIONS + " options.";
        if (filled.size() > MAX_OPTIONS) return "Use at most " + MAX_OPTIONS + " options.";
        for (String option : filled) {
            if (!fits(option, MAX_OPTION)) return "Keep each option to one line of " + MAX_OPTION + " characters.";
        }
        if (new HashSet<>(filled).size() != filled.size()) return "Each option must be different.";
        return null;
    }
}
