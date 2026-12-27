package org.messengpui.nativeapp;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.function.Consumer;
import org.messengpui.nativeapp.ChatDrafts.Draft;
import org.messengpui.nativeapp.Mentions.Member;
import org.messengpui.nativeapp.Mentions.Query;
import org.messengpui.nativeapp.Mentions.Span;
import org.messengpui.nativeapp.NativeSendFlow.Kind;

/** All names and text are synthetic. */
public final class MentionsTest {
    private static int checks;

    private static void check(boolean result, String name) {
        ++checks;
        if (!result) throw new AssertionError(name);
    }

    /** Whether someone of this name is meant, which the core says. */
    private static boolean matches(String name, String typed) {
        return !Mentions.matching(java.util.Collections.singletonList(new Mentions.Member("1", name, "")), typed).isEmpty();
    }

    public static void main(String[] args) {
        matching();
        queries();
        members();
        edits();
        drafts();
        sending();
        System.out.println("MentionsTest: " + checks + " checks passed");
    }

    private static void matching() {
        check(matches("Ana Maria Lopez", "ma"), "a later word");
        check(matches("Ana Maria Lopez", "maria lo"), "across words");
        check(matches("\u00C9lodie \u0110\u1ED7", "elo") && matches("\u00C9lodie \u0110\u1ED7", "DO"), "accents and case");
        check(matches("Jos\u00E9", "jos\u00E9") && matches("Jose\u0301", "jos\u00E9"), "either normal form");
        check(!matches("Ana Maria", "ria") && !matches("Ana", "anaa"), "only from a word start");
        check(matches("Anne-Marie", "mar"), "after a hyphen");
        check(matches("\u0633\u0627\u0631\u0629 \u0639\u0644\u064A", "\u0639\u0644"), "right to left");
        List<Member> many = new ArrayList<>();
        for (int i = 0; i < 9; i++) many.add(new Member("" + (i + 1), "Sam " + i, ""));
        check(Mentions.matching(many, "").size() == 5, "a short list");
        many.add(new Member("20", "Robin", "Alexandra"));
        check(Mentions.matching(many, "alex").get(0).id.equals("20"), "the other name matches too");
    }

    private static void queries() {
        List<Span> none = new ArrayList<>();
        Query q = Mentions.query("hi @sa", 6, none);
        check(q != null && q.start == 3 && q.end == 6 && q.text.equals("sa"), "at a word start");
        check(Mentions.query("@", 1, none).text.isEmpty(), "just the sign");
        check(Mentions.query("(@sa", 4, none) != null, "after a bracket");
        check(Mentions.query("a@b", 3, none) == null, "not inside a word");
        check(Mentions.query("@ sa", 4, none) == null, "not followed by a space");
        check(Mentions.query("@sa\nx", 5, none) == null, "not across lines");
        check(Mentions.query("@sa", 0, none) == null && Mentions.query("@sa", 9, none) == null
                && Mentions.query("@sa", -1, none) == null, "a cursor out of range");
        String far = "@" + "x".repeat(Mentions.MAX_QUERY + 1);
        check(Mentions.query(far, far.length(), none) == null, "too far back");
        check(Mentions.query("@Sam and", 8, Arrays.asList(new Span(0, "1", "@Sam"))) == null, "an inserted name");
    }

    private static void members() {
        String[] values = {"0", "2", "1", "1", "Group", "0", "0", "", "0", "0", "", "", "0", "13 14 16 19 20", "0",
                "900", "Me Myself", "", "0", "8", "Sam Sample", "Sammy", "0", "9", "", "", "0"};
        List<Member> plain = MentionMembers.of(ChatManageFlow.Chat.parse(values), "900");
        check(plain.size() == 2 && plain.get(0).name.equals("Sammy") && plain.get(0).alias.equals("Sam Sample"),
                "nickname first, self and nameless left out");
        check(plain.get(1).id.isEmpty() && Mentions.label(plain.get(1)).equals("@everyone"), "everyone in a plain group");
        values[0] = "1";
        values[1] = "16";
        List<Member> secret = MentionMembers.of(ChatManageFlow.Chat.parse(values), "900");
        check(secret.size() == 1 && secret.get(0).id.equals("8"), "no everyone with encryption");
        for (String[] other : new String[][] {{"0", "1"}, {"1", "15"}, {"1", "2"}, {"0", "16"}}) {
            values[0] = other[0];
            values[1] = other[1];
            check(MentionMembers.of(ChatManageFlow.Chat.parse(values), "900").isEmpty(), "only groups");
        }
        check(MentionMembers.of(null, "900").isEmpty(), "an unreadable chat");
    }

    private static List<Span> edit(List<Span> spans, String before, int start, int removed, String added) {
        String after = before.substring(0, start) + added + before.substring(start + removed);
        return Mentions.edited(spans, before, after, start, removed, added.length());
    }

    private static void edits() {
        // The wave is two units, so the name starts at 3.
        String text = "\uD83D\uDC4B @Ana hi";
        List<Span> spans = Arrays.asList(new Span(3, "7", "@Ana"));
        check(Mentions.valid(text, spans).size() == 1, "valid after an emoji");
        check(Mentions.pairs(spans)[0] == 3 && Mentions.pairs(spans)[1] == 4, "UTF-16 units");
        check(edit(spans, text, 0, 0, "yo ").get(0).start == 6, "typing before moves it");
        check(edit(spans, text, 0, 2, "").get(0).start == 1, "deleting before moves it");
        check(edit(spans, text, 10, 0, "!").get(0).start == 3, "typing after keeps it");
        check(edit(spans, text, 7, 0, ",").get(0).start == 3, "typing right after keeps it");
        check(edit(spans, text, 3, 0, "(").get(0).start == 4, "typing right before moves it");
        check(edit(spans, text, 5, 0, "x").isEmpty(), "typing inside makes it plain text");
        check(edit(spans, text, 6, 1, "").isEmpty(), "deleting its last letter too");
        check(edit(spans, text, 7, 1, "").size() == 1, "deleting the space beside it is ordinary");
        check(edit(spans, text, 0, text.length(), "").isEmpty(), "clearing the box");
        // A keyboard reports the whole word it is composing.
        check(edit(spans, text, 3, 4, "@Ana").size() == 1, "an unchanged replacement");
        check(edit(spans, text, 3, 4, "@Anas").size() == 1, "letters added at the end");
        check(edit(spans, text, 3, 4, "@Anb").isEmpty(), "a changed letter");
        String two = "@Al @Al";
        List<Span> pair = Arrays.asList(new Span(0, "1", "@Al"), new Span(4, "2", "@Al"));
        List<Span> left = edit(pair, two, 0, 4, "");
        check(left.size() == 1 && left.get(0).id.equals("2") && left.get(0).start == 0, "the second of two alike stays itself");
        check(Mentions.valid("@Ana", Arrays.asList(new Span(0, "1", "@Ana"), new Span(2, "2", "na"))).size() == 1, "no overlap");
        check(Mentions.valid("@An", Arrays.asList(new Span(0, "1", "@Ana"))).isEmpty(), "past the end");
        check(Mentions.edited(spans, text, text, 99, 1, 1).isEmpty(), "an impossible report");
    }

    private static void drafts() {
        String text = "\uD83D\uDC4B @Ana and @everyone";
        List<Span> spans = Arrays.asList(new Span(3, "7", "@Ana"), new Span(12, "", "@everyone"));
        String saved = Mentions.encode(spans);
        check(saved.equals("3,4,7;12,9,"), saved);
        List<Span> back = Mentions.decode(saved, text);
        check(back.size() == 2 && back.get(1).id.isEmpty() && back.get(1).label.equals("@everyone"), "restored");
        check(Mentions.encode(new ArrayList<>()).isEmpty() && Mentions.decode("", text).isEmpty(), "none");
        for (String damaged : new String[] {"x", "3,4", "3,4,x", "-1,4,7", "3,0,7", "3,99,7", "2147483647,2147483647,7",
                "99999999999,4,7", "0,2,7", ";;;", "3,4,7,9"}) {
            check(Mentions.decode(damaged, text).isEmpty(), damaged);
        }

        ArrayDeque<Runnable> worker = new ArrayDeque<>(), main = new ArrayDeque<>();
        String[][] disk = {{"", null, null, ""}};
        NativeChatDrafts drafts = new NativeChatDrafts("7", worker::add, main::add, new NativeChatDrafts.Files() {
            public String[] update(int route, String thread, String words, String reply) { return update(route, thread, words, reply, null); }
            @Override public String[] update(int route, String thread, String words, String reply, String mentions) {
                if (words != null) disk[0] = new String[] {words, reply, null, mentions == null ? "" : mentions};
                return words == null ? disk[0] : new String[0];
            }
        });
        ChatDrafts.Slot slot = drafts.open(Kind.PLAIN, "group");
        slot.write(new Draft(text, null, saved), ok -> check(ok, "written"));
        Draft[] read = new Draft[1];
        slot.read(value -> read[0] = value);
        while (!worker.isEmpty()) worker.remove().run();
        while (!main.isEmpty()) main.remove().run();
        check(read[0] != null && read[0].mentions.equals(saved) && read[0].text.equals(text), "read back");
        check(!read[0].same(new Draft(text, null)), "names are part of a draft");
        slot.close();
        // Text typed outside the chat never replaces a draft that names someone.
        boolean[] swapped = {true};
        drafts.swap(Kind.PLAIN, "group", text, "other", answer -> swapped[0] = answer);
        while (!main.isEmpty() || !worker.isEmpty()) (main.isEmpty() ? worker : main).remove().run();
        check(!swapped[0] && disk[0][0].equals(text), "the draft keeps its names");
    }

    private static final class Session implements NativeSendFlow.Sender {
        final List<String> calls = new ArrayList<>();
        public boolean allowed() { return true; }
        public void checkThread(String thread, Consumer<Kind> done) { done.accept(Kind.PLAIN); }
        public long send(String thread, Kind kind, String text) { calls.add("send " + text); return calls.size(); }
        @Override public long reply(String thread, Kind kind, String target, String text) {
            calls.add("reply " + target + " " + text);
            return calls.size();
        }
        @Override public long mention(String thread, Kind kind, String target, String text, String[] ids, int[] spans) {
            calls.add("mention " + target + " " + text + " " + Arrays.toString(ids) + Arrays.toString(spans));
            return calls.size();
        }
        public NativeSendFlow.Outcome outcome(long request) { return new NativeSendFlow.Outcome("confirmed", null, 0); }
        public boolean live() { return true; }
    }

    private static void sending() {
        Session session = new Session();
        NativeSendFlow flow = new NativeSendFlow(session, null);
        flow.open("group");
        List<Span> ana = Arrays.asList(new Span(0, "7", "@Ana"));
        check(!flow.submit("Ana", ana) && !flow.submit(" @Ana", ana) && !flow.submit("@An", ana), "names not in the sent text");
        check(session.calls.isEmpty(), "nothing handed over");
        check(flow.submit("@Ana hi ", ana), "sent");
        check(session.calls.equals(Arrays.asList("mention null @Ana hi  [7][0, 4]")), session.calls.toString());
        flow.refresh();
        check(flow.submit("hello", new ArrayList<>()), "no names");
        flow.refresh();
        check(flow.submitReply("group", "m1", "@Ana", ana), "a reply with a name");
        flow.refresh();
        check(flow.submitReply("group", "m1", "ok", new ArrayList<>()), "a plain reply");
        check(session.calls.subList(1, 4).equals(Arrays.asList("send hello", "mention m1 @Ana [7][0, 4]", "reply m1 ok")),
                session.calls.toString());
    }
}
