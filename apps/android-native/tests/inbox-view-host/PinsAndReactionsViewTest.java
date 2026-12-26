package org.messengpui.nativeapp;

import android.content.Context;
import android.view.View;
import android.view.ViewGroup;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.Executor;
import java.util.function.BooleanSupplier;
import java.util.function.Function;

/** The pinned list, the reactions sheet, and pinning and taking a reaction back from a chat. */
public final class PinsAndReactionsViewTest {
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    public static void main(String[] args) {
        pinnedRows();
        arrivingPins();
        nothingPinned();
        reactionRowsAndFilters();
        takingBackFromTheSheet();
        pagesAndLateAnswers();
        pinningFromTheChat();
        pinningInAnEncryptedChat();
        theRemoverChecksAgain();
        answersFromTheViewer();
        replyingFromTheViewer();
        System.out.println("PASS " + assertions + " pin and reaction view assertions.");
    }

    /** Every text under a view, in order. */
    private static void texts(View view, List<TextView> found) {
        if (view instanceof TextView) found.add((TextView) view);
        if (view instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) view;
            for (int i = 0; i < group.getChildCount(); i++) texts(group.getChildAt(i), found);
        }
    }

    private static String said(View view) {
        List<TextView> found = new ArrayList<>();
        texts(view, found);
        StringBuilder out = new StringBuilder();
        for (TextView text : found) {
            if (text.getText().length() == 0) continue;
            out.append(out.length() == 0 ? "" : "|").append(text.getText());
        }
        return out.toString();
    }

    private static TextView find(View view, String exactly) {
        List<TextView> found = new ArrayList<>();
        texts(view, found);
        for (TextView text : found) if (exactly.contentEquals(text.getText())) return text;
        return null;
    }

    /** The first view under this one, itself included, described to a screen reader like this. */
    private static View described(View view, String start) {
        CharSequence description = view.getContentDescription();
        if (description != null && description.toString().startsWith(start)) return view;
        if (view instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) view;
            for (int i = 0; i < group.getChildCount(); i++) {
                View found = described(group.getChildAt(i), start);
                if (found != null) return found;
            }
        }
        return null;
    }

    /** The letter on the circle of the row described like this. */
    private static String letter(View view, String row) {
        View circle = ((ViewGroup) described(view, row)).getChildAt(0);
        return ((InitialDrawable) circle.getBackground()).letter;
    }

    private static NativeInbox.Message pin(String id, String sender, String name, String body) {
        return new NativeInbox.Message(id, "42", sender, body, 1_000, null, null, null, false, -1, name);
    }

    private static void pinnedRows() {
        LinearLayout content = new LinearLayout(new Context());
        List<String> did = new ArrayList<>();
        NativeInbox.Message theirs = pin("a", "8", "Sam", "lunch at one");
        PinnedList.fill(content, Palette.LIGHT, "7", new NativeInbox.Message[]{
                theirs, pin("b", "7", "Me", "bring keys"), pin("gone", "", null, "") }, false,
                at -> "at " + at, row -> did.add("open " + row.id), id -> did.add("unpin " + id));
        check("Sam|lunch at one|at 1000|Unpin|You|bring keys|at 1000|Unpin|Message unavailable|Unpin"
                .equals(said(content)), "sender, excerpt and time: " + said(content));
        described(content, "Sam. lunch at one. at 1000. Show in chat").performClick();
        described(content, "Unpin message from Sam: lunch at one").performClick();
        TextView missing = find(content, "Message unavailable");
        View holder = (View) missing.getParent();
        check(described(content, "Message unavailable") == null && !holder.isFocusable()
                && missing.getImportantForAccessibility() == View.IMPORTANT_FOR_ACCESSIBILITY_AUTO,
                "read once, as the plain text it is");
        check(!holder.performClick(), "an unsaved message opens nothing");
        described(content, "Unpin unavailable message").performClick();
        check("[open a, unpin a, unpin gone]".equals(did.toString()), "each press once: " + did);
    }

    private static void arrivingPins() {
        LinearLayout content = new LinearLayout(new Context());
        PinnedList.fill(content, Palette.LIGHT, "7", new NativeInbox.Message[]{
                pin("a", "8", "Sam", "lunch at one"), pin("old", "", null, "") }, true,
                at -> "at " + at, row -> {}, id -> {});
        check("Sam|lunch at one|at 1000|Unpin|Loading…|Unpin".equals(said(content)),
                "an older message is on its way: " + said(content));
    }

    private static void nothingPinned() {
        LinearLayout content = new LinearLayout(new Context());
        PinnedList.fill(content, Palette.LIGHT, "7", new NativeInbox.Message[0], false, at -> "", row -> {}, id -> {});
        check("No pinned messages|Messages pinned from this chat will appear here.".equals(said(content)),
                said(content));
    }

    /** A saved list the sheet reads, a page at a time as the store answers it. */
    private static final class Saved implements ReactionSheet.Source {
        final List<NativeInbox.Reaction> people = new ArrayList<>();
        final List<String> asked = new ArrayList<>();
        boolean unreadable;

        void add(String sender, String name, String emoji) {
            people.add(new NativeInbox.Reaction(sender, name, emoji));
        }

        @Override public String[] counts() {
            if (unreadable) return null;
            int x = 0;
            for (NativeInbox.Reaction one : people) if (one.emoji.equals("x")) x++;
            return new String[]{ "" + people.size(), "x", "" + x, "y", "" + (people.size() - x) };
        }

        @Override public NativeInbox.Reaction[] people(String after, String emoji) {
            asked.add(after + "/" + emoji);
            List<NativeInbox.Reaction> out = new ArrayList<>();
            for (NativeInbox.Reaction one : people) {
                if (emoji != null && !emoji.equals(one.emoji)) continue;
                if (after != null && one.sender.compareTo(after) <= 0) continue;
                if (out.size() <= NativeInbox.REACTION_PAGE) out.add(one);
            }
            return out.toArray(new NativeInbox.Reaction[0]);
        }
    }

    private static final class Sheet {
        final Saved saved = new Saved();
        final List<String> did = new ArrayList<>();
        final ArrayDeque<Runnable> held = new ArrayDeque<>();
        boolean hold, taken = true;
        ReactionSheet sheet;

        Sheet open(boolean removable) {
            Executor now = Runnable::run;
            Executor later = task -> {
                if (hold) held.add(task);
                else task.run();
            };
            BooleanSupplier takeBack = removable ? () -> {
                did.add("take back");
                return taken;
            } : null;
            sheet = new ReactionSheet(new Context(), Palette.LIGHT, "7", saved, now, later,
                    (circle, sender) -> did.add("picture " + sender), takeBack, () -> did.add("close"),
                    () -> did.add("refused"));
            sheet.open();
            return this;
        }

        View view() { return sheet.view(); }
    }

    private static void reactionRowsAndFilters() {
        Sheet s = new Sheet();
        s.saved.add("7", "Me", "x");
        s.saved.add("8", "Sam", "y");
        s.saved.add("9", null, "y");
        s.open(false);
        check("Reactions|All 3|x 1|y 2|You|x|Sam|y|Facebook user|y".equals(said(s.view())), said(s.view()));
        check("[picture 7, picture 8, picture 9]".equals(s.did.toString()), "saved pictures by sender: " + s.did);
        check(find(s.view(), ReactionSheet.TAKE_BACK) == null, "no way back where it cannot be taken");
        check(!described(s.view(), "You, x").performClick(), "and the row does nothing");
        TextView all = find(s.view(), "All 3"), y = find(s.view(), "y 2");
        check("All 3, selected".contentEquals(all.getContentDescription()), "all is on");
        y.performClick();
        check("Reactions|All 3|x 1|y 2|Sam|y|Facebook user|y".equals(said(s.view())), said(s.view()));
        check(find(s.view(), "y 2") == y && "y 2, selected".contentEquals(y.getContentDescription())
                && "All 3".contentEquals(all.getContentDescription()), "the same chips, another one on");
        int reads = s.saved.asked.size();
        y.performClick();
        check(s.saved.asked.size() == reads, "the chosen filter reads nothing again");
        all.performClick();
        check(said(s.view()).contains("You|x|Sam"), "all again");

        check("M".equals(letter(s.view(), "You, x")), "one's own circle takes its saved name");
        // Without a saved name the circle is for "You", never for the placeholder others get.
        for (String unsaved : new String[] {null, "", "7", "Facebook user"}) {
            Sheet own = new Sheet();
            own.saved.add("7", unsaved, "x");
            own.saved.add("9", null, "y");
            own.open(false);
            check("Y".equals(letter(own.view(), "You, x")), "own circle without a name, saved as " + unsaved);
            check("F".equals(letter(own.view(), "Facebook user, y")), "another person's is as before");
        }

        Sheet broken = new Sheet();
        broken.saved.unreadable = true;
        broken.open(false);
        check("Reactions|Couldn’t load reactions".equals(said(broken.view())), said(broken.view()));
    }

    private static void takingBackFromTheSheet() {
        Sheet s = new Sheet();
        s.saved.add("7", "Me", "x");
        s.saved.add("8", "Sam", "y");
        s.open(true);
        check("Reactions|All 2|x 1|y 1|You|Tap to remove|x|Sam|y".equals(said(s.view())), said(s.view()));
        check(!described(s.view(), "Sam, y").performClick(), "only one's own row removes");
        s.did.clear();
        described(s.view(), "You, x. Tap to remove").performClick();
        check("[take back, close]".equals(s.did.toString()), "removed and closed: " + s.did);
        s.did.clear();
        s.taken = false;
        described(s.view(), "You, x").performClick();
        check("[take back, refused, close]".equals(s.did.toString()), "says when it could not: " + s.did);
    }

    private static void pagesAndLateAnswers() {
        Sheet s = new Sheet();
        for (int i = 0; i < 120; i++) s.saved.add(String.format("p%03d", i), "Person " + i, i % 2 == 0 ? "x" : "y");
        s.open(false);
        // As the sheet stands on a screen, inside a scroll that a new page must start at the top of.
        int[] scrolled = {-1};
        new android.widget.ScrollView(new Context()) {
            @Override public void scrollTo(int x, int y) { scrolled[0] = y; }
        }.addView(s.view());
        check(find(s.view(), "Person 49") != null && find(s.view(), "Person 50") == null, "fifty at a time");
        check(find(s.view(), "Previous") == null, "nothing before the first page");
        TextView next = find(s.view(), "Next");
        next.performClick();
        next.performClick();
        check(find(s.view(), "Person 50") != null && find(s.view(), "Person 49") == null
                && s.saved.asked.size() == 2, "one page further: " + s.saved.asked);
        check(scrolled[0] == 0, "from its top");
        find(s.view(), "Next").performClick();
        check(find(s.view(), "Person 119") != null && find(s.view(), "Next") == null, "the last twenty");
        find(s.view(), "Previous").performClick();
        check("p049/null".equals(s.saved.asked.get(s.saved.asked.size() - 1)), "back by its boundary");

        // An answer that arrives after another filter was chosen is dropped.
        s.hold = true;
        find(s.view(), "x 60").performClick();
        find(s.view(), "y 60").performClick();
        Runnable first = s.held.remove(), second = s.held.remove();
        second.run();
        first.run();
        check(find(s.view(), "Person 1") != null && find(s.view(), "Person 0") == null,
                "the newest choice stays: " + said(s.view()));
    }

    private static NativeInbox.Message row(String id, String body, long at, String mine) {
        return new NativeInbox.Message(id, NativeInboxViewTest.SECOND.threadId, "peer", body, at, null,
                NativeInbox.Activity.EMPTY, null, false, -1, null, false, NativeInbox.KIND_TEXT, false, false,
                mine == null ? null : mine + " 1", null, false, mine);
    }

    /** A signed-in chat on a plain route, keeping what it asks of the chat tools. */
    private static final class Chat implements AutoCloseable {
        final NativeInboxViewTest.ScriptedSender session = new NativeInboxViewTest.ScriptedSender();
        final List<String> did = new ArrayList<>();
        Function<NativeInbox.Message, BooleanSupplier> remover;
        Function<NativeInbox.Message, ViewerAnswer> answers;
        /** How the chat forgets a message: 1 for the account, as a plain chat does. */
        int removal = 1;
        /** Who asked whether an encrypted chat takes a pin, and how to answer. */
        final List<String> asked = new ArrayList<>();
        java.util.function.Consumer<Boolean> sealed;
        String picked;
        final NativeInboxViewTest.Inbox h;

        Chat(NativeInbox.Message... newestFirst) {
            NativeInboxViewTest.senderForNext = session;
            NativeInboxViewTest.featuresForNext = new NativeInboxView.Features() {
                public void avatar(TextView view, String thread) {}
                public void openMedia(NativeInbox.Message row) {}
                public void pick(String thread, NativeSendBar bar) {}
                public int accent(String thread) { return Palette.LIGHT.outgoing; }
                public void details(String thread, Runnable refresh, Runnable search) {}
                public void dispose() {}
                public boolean supportsRemoval() { return true; }
                public void removalKind(String thread, java.util.function.IntConsumer ready) { ready.accept(removal); }
                public void sealedPin(NativeInbox.Message row, java.util.function.Consumer<Boolean> ready) {
                    asked.add(row.id);
                    sealed = ready;
                }
                public void pinMessage(NativeInbox.Message row, boolean pin) { did.add(row.id + " " + pin); }
                public void unreacts(Function<NativeInbox.Message, BooleanSupplier> value) { remover = value; }
                public void answers(Function<NativeInbox.Message, ViewerAnswer> value) { answers = value; }
                public void pickEmoji(java.util.function.Consumer<String> done) { done.accept(picked); }
            };
            try {
                h = new NativeInboxViewTest.Inbox();
                h.complete(null, null, NativeInboxViewTest.page(null, NativeInboxViewTest.SECOND));
                h.row(0, null).performClick();
                h.drain();
                read(newestFirst);
            } finally {
                NativeInboxViewTest.senderForNext = null;
                NativeInboxViewTest.featuresForNext = null;
            }
            session.checks.remove(0).accept(NativeSendFlow.Kind.PLAIN);
        }

        private void read(NativeInbox.Message... newestFirst) {
            h.complete(NativeInboxViewTest.SECOND.threadId, null,
                    NativeInboxViewTest.page(NativeInboxViewTest.HISTORY, newestFirst));
        }

        String mark(int position) {
            LinearLayout row = h.row(position, null);
            TextView mark = (TextView) row.getChildAt(row.getChildCount() - 3);
            return mark.getVisibility() == View.VISIBLE ? mark.getText().toString() : "";
        }

        void hold(int position) {
            ((TextView) h.row(position, null).getChildAt(4)).performLongClick();
            h.tap("More");
        }

        /** The composer's box, wherever the signed-in layout puts it. */
        android.widget.EditText box() {
            List<TextView> found = new ArrayList<>();
            texts(NativeInboxViewTest.part(h.rootView, 7), found);
            for (TextView text : found)
                if (text instanceof android.widget.EditText) return (android.widget.EditText) text;
            throw new AssertionError("no composer");
        }

        void sendTyped(String words) {
            box().setText(words);
            described(NativeInboxViewTest.part(h.rootView, 7), "Send").performClick();
        }

        @Override public void close() { h.close(); }
    }

    private static void pinningFromTheChat() {
        NativeInbox.Message pinned = row("kept", "pinned words", 2, null);
        pinned.pinned = true;
        try (Chat chat = new Chat(pinned, row("other", "plain words", 1, null))) {
            // The list shows the newest at the bottom.
            check("".equals(chat.mark(0)) && "Pinned".equals(chat.mark(1)), "a mark on the pinned bubble only");
            chat.hold(1);
            check(chat.h.button("Unpin") != null && chat.h.button("Pin") == null, "a pinned message is unpinned");
            chat.h.tap("Unpin");
            chat.hold(0);
            check(chat.h.button("Unpin") == null, "another is not");
            chat.h.tap("Pin");
            check("[kept false, other true]".equals(chat.did.toString()) && chat.session.sent.isEmpty(),
                    "asked once each: " + chat.did);
        }
    }

    private static void pinningInAnEncryptedChat() {
        try (Chat chat = new Chat(row("7001", "sealed words", 2, null), row("7002", "more words", 1, null))) {
            // Removal there is for this device only, so the pin is asked about for the held message.
            chat.removal = 2;
            chat.mark(0);
            chat.mark(1);
            check(chat.asked.isEmpty(), "no read for a row on screen: " + chat.asked);
            chat.hold(0);
            check("[7002]".equals(chat.asked.toString()), "the held message only: " + chat.asked);
            check(chat.h.button("Pin") == null && chat.h.button("Unpin") == null, "nothing before the answer");
            chat.sealed.accept(false);
            check(chat.h.button("Pin") == null, "nothing where the chat would not take it");
            chat.sealed.accept(true);
            check(chat.h.button("Pin") != null, "offered once the chat says so");
            chat.h.tap("Pin");
            check("[7002 true]".equals(chat.did.toString()) && chat.session.sent.isEmpty(), "asked once: " + chat.did);
            java.util.function.Consumer<Boolean> late = chat.sealed;
            chat.hold(1);
            late.accept(true);
            check(chat.h.button("Pin") == null, "an answer about another message is dropped");
        }
    }

    private static void answersFromTheViewer() {
        NativeInbox.Message plain = row("m", "words", 2, null), loved = row("n", "more", 1, "\u2764");
        try (Chat chat = new Chat(plain, loved)) {
            ViewerAnswer answer = chat.answers.apply(plain);
            check(answer != null && answer.replies() && answer.mine() == null, "offered where the chat can be written to");
            check(answer.react("\uD83D\uDC4D") && chat.session.sent.size() == 1
                    && chat.session.sent.get(0).endsWith("|react|m|\uD83D\uDC4D"), "the chat's path: " + chat.session.sent);
            check(!answer.react("\uD83D\uDC4D") && !answer.react("\uD83D\uDE06") && chat.session.sent.size() == 1,
                    "one request while it is unanswered");
            check(chat.answers.apply(plain) != null, "a reply to it can still be written meanwhile");
        }
        try (Chat chat = new Chat(plain, loved)) {
            ViewerAnswer answer = chat.answers.apply(loved);
            check("\u2764".equals(answer.mine()) && answer.react("\u2764\uFE0F")
                    && chat.session.sent.get(0).endsWith("|react|n|"), "the reaction already there takes it off");
        }
        try (Chat chat = new Chat(plain)) {
            // Older than the loaded pages: the viewer pages back further than the chat has.
            check(chat.answers.apply(row("old", "earlier", 0, null)).react("x") && chat.session.sent.get(0)
                    .endsWith("|react|old|x"), "an older one can be reacted to");
        }
        try (Chat chat = new Chat(plain)) {
            NativeInbox.Message gone = row("g", "", 1, null);
            check(chat.answers.apply(new NativeInbox.Message("g", gone.threadId, "peer", "", 1, null,
                    NativeInbox.Activity.EMPTY, null, false, -1, null, false, NativeInbox.KIND_TEXT, false, true,
                    null)) == null, "nothing for an unsent one");
            NativeInbox.Message elsewhere = new NativeInbox.Message("m", "another-chat", "peer", "words", 1);
            check(chat.answers.apply(elsewhere) == null, "nor for one from another chat");
        }
        try (Chat chat = new Chat(plain)) {
            ViewerAnswer answer = chat.answers.apply(plain);
            chat.picked = "two words";
            List<String> chosen = new ArrayList<>();
            answer.another(chosen::add);
            chat.picked = null;
            answer.another(chosen::add);
            chat.picked = "\uD83C\uDF89";
            answer.another(chosen::add);
            check("[\uD83C\uDF89]".equals(chosen.toString()) && chat.session.sent.isEmpty(),
                    "one emoji from the picker, and nothing sent by picking: " + chosen);
            chat.h.controller.refreshHistory();
            chat.h.drain();
            chat.read(row("m", "words", 2, "\uD83D\uDE06"));
            check(!answer.react("\uD83D\uDC4D") && chat.session.sent.isEmpty(),
                    "one's reaction changed since the bar was opened");
            check("\uD83D\uDE06".equals(chat.answers.apply(plain).mine()), "the loaded copy is the one asked");
        }
        try (Chat chat = new Chat(plain)) {
            ViewerAnswer answer = chat.answers.apply(plain);
            chat.session.off = true;
            chat.h.view.refreshSend();
            check(!answer.react("x") && !answer.reply() && chat.session.sent.isEmpty()
                    && chat.answers.apply(plain) == null, "sending was switched off meanwhile");
        }
    }

    private static void replyingFromTheViewer() {
        NativeInbox.Message theirs = row("m", "words", 2, null);
        NativeInbox.Message own = new NativeInbox.Message("own", theirs.threadId, "local-owner", "my words", 1);
        try (Chat chat = new Chat(theirs, own)) {
            check(chat.answers.apply(theirs).reply() && chat.session.sent.isEmpty(), "quoting sends nothing");
            chat.sendTyped("yes");
            check(chat.session.sent.size() == 1 && chat.session.sent.get(0).endsWith("|reply|PLAIN|m|yes"),
                    "the next message quotes it: " + chat.session.sent);
        }
        try (Chat chat = new Chat(theirs, own)) {
            ViewerAnswer before = chat.answers.apply(theirs);
            ((TextView) chat.h.row(0, null).getChildAt(4)).performLongClick();
            chat.h.tap("Edit");
            ViewerAnswer editing = chat.answers.apply(theirs);
            check(editing != null && !editing.replies() && !editing.reply() && !before.reply(),
                    "no reply over an edit in progress, as from the held message");
            check("my words".contentEquals(chat.box().getText()), "and the edit is untouched");
        }
    }

    private static void theRemoverChecksAgain() {
        NativeInbox.Message mine = row("m", "words", 1, "\u2764");
        try (Chat chat = new Chat(mine)) {
            check(chat.remover.apply(row("m", "words", 1, null)) == null, "nothing of one's own to remove");
            BooleanSupplier press = chat.remover.apply(mine);
            check(press != null && press.getAsBoolean(), "removable");
            check(chat.session.sent.size() == 1 && chat.session.sent.get(0).endsWith("|react|m|"),
                    "the same request as from the held message: " + chat.session.sent);
        }
        try (Chat chat = new Chat(mine)) {
            BooleanSupplier press = chat.remover.apply(mine);
            chat.session.off = true;
            chat.h.view.refreshSend();
            check(!press.getAsBoolean() && chat.session.sent.isEmpty(), "sending was switched off meanwhile");
            check(chat.remover.apply(mine) == null, "and is not offered again");
        }
    }
}
