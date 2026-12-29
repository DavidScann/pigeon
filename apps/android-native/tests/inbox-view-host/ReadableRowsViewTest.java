package org.messengpui.nativeapp;

import android.content.Context;
import android.view.View;
import android.view.ViewGroup;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;

/** The cards of a shared place and a received poll, and the way to an edited message's earlier texts. */
public final class ReadableRowsViewTest {
    private static final String OWNER = "owner", PEER = "ada";
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    private static final class Look implements NativeInboxView.Features {
        final List<String> mapped = new ArrayList<>();
        final List<NativeInbox.Message> listed = new ArrayList<>();
        final List<Polls.Choice> asked = new ArrayList<>();

        @Override public void pollVoters(Polls.Choice choice) { asked.add(choice); }
        @Override public void openMap(String geoUri) { mapped.add(geoUri); }
        @Override public void avatar(TextView view, String key) {}
        @Override public void earlierTexts(NativeInbox.Message row) { listed.add(row); }
        final List<NativeInbox.Message> opened = new ArrayList<>();
        final List<Runnable> work = new ArrayList<>();
        String plainName;
        long session = 1, size = 24;
        int reads;
        final MediaFacts facts = new MediaFacts(new MediaFacts.Files() {
            @Override public long session() { return session; }
            @Override public String name(long s, NativeInbox.Message row) { reads++; return plainName; }
            @Override public long size(long s, NativeInbox.Message row) { return size; }
            @Override public int seconds(long s, NativeInbox.Message row) { reads++; return 4; }
        }, work::add, Runnable::run);

        void read() {
            List<Runnable> now = new ArrayList<>(work);
            work.clear();
            for (Runnable one : now) one.run();
        }

        @Override public boolean namesFiles() { return true; }
        @Override public long mediaStamp(NativeInbox.Message row) { return 1; }
        @Override public MediaFacts.Fact fact(NativeInbox.Message row,
                java.util.function.Consumer<MediaFacts.Fact> later) { return facts.of(row, later); }
        @Override public void openMedia(NativeInbox.Message row) { opened.add(row); }
        @Override public void pick(String thread, NativeSendBar bar) {}
        @Override public int accent(String thread) { return Palette.LIGHT.outgoing; }
        @Override public void details(String thread, Runnable refresh, Runnable search) {}
        @Override public void dispose() {}
    }

    private static final Look look = new Look();

    /** A chat's adapter; rows are given newest first, and shown oldest first. */
    private static NativeInboxAdapter adapter(NativeInbox.Message... newestFirst) {
        NativeInboxAdapter adapter = new NativeInboxAdapter(new Context(), 1f, m -> {}, p -> {}, m -> {}, r -> {});
        adapter.features = look;
        adapter.palette = Palette.LIGHT;
        adapter.showWebThreads(one -> OWNER.equals(one.senderId), OWNER::equals);
        adapter.submit(NativeInboxController.Screen.HISTORY, Arrays.asList(newestFirst), null,
                Collections.<NativeInboxCompose.Pending>emptyList());
        return adapter;
    }

    private static NativeInbox.Message message(String id, int kind, String body, boolean edited, boolean unsent) {
        return new NativeInbox.Message(id, PEER, PEER, body, 1, null, null, null, false, -1, "Ada", false, kind,
                edited, unsent, null);
    }

    private static NativeInbox.Message place(String words, boolean live, boolean unsent) {
        NativeInbox.Message row = message("p", live ? NativeInbox.KIND_LIVE_LOCATION : NativeInbox.KIND_LOCATION,
                words, false, unsent);
        row.place = new String[] {"515000000", "-1250000", "Sample park", "1 Sample Road", live ? "1" : "0"};
        return row;
    }

    private static void texts(View view, List<String> into) {
        if (view.getVisibility() != View.VISIBLE) return;
        if (view instanceof TextView) into.add(String.valueOf(((TextView) view).getText()));
        if (view instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) view;
            for (int i = 0; i < group.getChildCount(); i++) texts(group.getChildAt(i), into);
        }
    }

    private static List<String> texts(View view) {
        List<String> found = new ArrayList<>();
        texts(view, found);
        return found;
    }

    private static ReadableCard card(LinearLayout row) {
        for (int i = 0; i < row.getChildCount(); i++) {
            if (row.getChildAt(i) instanceof ReadableCard) return (ReadableCard) row.getChildAt(i);
        }
        return null;
    }

    private static TextView labelled(LinearLayout row, String start) {
        for (int i = 0; i < row.getChildCount(); i++) {
            View child = row.getChildAt(i);
            if (child instanceof TextView && String.valueOf(((TextView) child).getText()).startsWith(start)) {
                return (TextView) child;
            }
        }
        return null;
    }

    private static void aPlaceIsACardThatOpensOnlyOnATap() {
        NativeInboxAdapter adapter = adapter(message("t", NativeInbox.KIND_TEXT, "sample", false, false),
                place("", false, false));
        LinearLayout row = (LinearLayout) adapter.getView(0, null, null);
        ReadableCard card = card(row);
        check(card != null && card.getVisibility() == View.VISIBLE, "a card");
        List<String> said = texts(card);
        check(said.equals(Arrays.asList("Sample park", "1 Sample Road", "Open in maps")), said.toString());
        check(row.getChildAt(4).getVisibility() == View.GONE, "no bubble over a card with no words");
        check(look.mapped.isEmpty(), "showing it opens nothing");
        check(card.open.performClick() && look.mapped.equals(Collections.singletonList(
                "geo:51.5000000,-0.1250000?q=51.5000000,-0.1250000")), look.mapped.toString());

        // The same row reused for words: the card goes, and its button does nothing for the old message.
        TextView old = card.open;
        LinearLayout other = (LinearLayout) adapter.getView(1, row, null);
        check(other == row, "the row was reused");
        check(card(other) == null || card(other).getVisibility() == View.GONE, "no card left behind");
        look.mapped.clear();
        old.performClick();
        check(look.mapped.isEmpty(), "a button of an earlier binding opens nothing");
    }

    private static void aFileIsACardWithItsNameAndSize() {
        NativeInbox.Message sealed = message("77", NativeInbox.KIND_DOCUMENT, "notes.txt", false, false);
        LinearLayout row = (LinearLayout) adapter(sealed).getView(0, null, null);
        ReadableCard card = card(row);
        check(card != null && texts(card).equals(Arrays.asList("notes.txt")), "the name before the size is read");
        check(row.getChildAt(4).getVisibility() == View.GONE, "the name is not said twice");
        look.read();
        check(texts(card).equals(Arrays.asList("notes.txt", "24 B")), texts(card).toString());
        check(card.performClick() && look.opened.equals(Collections.singletonList(sealed)), "a tap opens it");
        int before = look.reads;
        check(texts(card((LinearLayout) adapter(sealed).getView(0, null, null))).size() == 2 && look.reads == before,
                "known at once the second time");

        // A plain one keeps its caption in the bubble, and its name comes with the attachment.
        look.plainName = "plan.pdf";
        look.size = 0;
        NativeInbox.Message plain = message("mid.$a", NativeInbox.KIND_DOCUMENT, "sample words", false, false);
        row = (LinearLayout) adapter(plain).getView(0, null, null);
        check(texts(card(row)).equals(Arrays.asList("File")), texts(card(row)).toString());
        look.read();
        check(texts(card(row)).equals(Arrays.asList("plan.pdf")), texts(card(row)).toString());
        check(row.getChildAt(4).getVisibility() == View.VISIBLE
                && "sample words".contentEquals(((TextView) row.getChildAt(4)).getText()), "the caption stays");

        // A row reused before its facts arrive is not written over.
        NativeInbox.Message slow = message("78", NativeInbox.KIND_DOCUMENT, "slow.txt", false, false);
        NativeInboxAdapter both = adapter(slow, message("t", NativeInbox.KIND_TEXT, "sample", false, false));
        row = (LinearLayout) both.getView(1, null, null);
        both.getView(0, row, null);
        look.read();
        check(card(row).getVisibility() == View.GONE, "the card of an earlier binding stays away");

        // An unsent file has no card.
        check(card((LinearLayout) adapter(message("79", NativeInbox.KIND_DOCUMENT, "gone.txt", false, true))
                .getView(0, null, null)) == null, "unsent");
    }

    private static void lengthsRead() {
        NativeInbox.Message video = message("80", NativeInbox.KIND_VIDEO, "", false, false);
        List<Integer> told = new ArrayList<>();
        int before = look.reads;
        check(look.facts.of(video, fact -> told.add(fact.seconds)) == null
                && look.facts.of(video, fact -> told.add(fact.seconds)) == null, "not known yet");
        look.read();
        check(told.equals(Arrays.asList(4, 4)) && look.reads == before + 1, "one read tells both");
        check(look.facts.of(video, null).seconds == 4, "then it is known");
        check(MediaFacts.length(0).isEmpty() && "0:04".equals(MediaFacts.length(4))
                && "12:30".equals(MediaFacts.length(750)) && "1:02:03".equals(MediaFacts.length(3723)), "lengths");
        // Nothing is asked without a session, nor told after it changed.
        look.session = 0;
        NativeInbox.Message other = message("81", NativeInbox.KIND_VIDEO, "", false, false);
        check(look.facts.of(other, null) == null && look.work.isEmpty(), "no session, no read");
        look.session = 1;
        look.facts.of(other, fact -> told.add(9));
        look.session = 2;
        look.read();
        check(told.size() == 2, "another session's answer is dropped");
        look.session = 1;
        // A failed read is asked again.
        look.facts.of(other, fact -> told.add(fact.seconds));
        look.read();
        check(told.size() == 3, "asked again");
    }

    private static void typedWordsStayAndALiveOneIsNeverCurrent() {
        LinearLayout row = (LinearLayout) adapter(place("sample words", true, false)).getView(0, null, null);
        check("sample words".contentEquals(((TextView) row.getChildAt(4)).getText())
                && row.getChildAt(4).getVisibility() == View.VISIBLE, "only the typed words in the bubble");
        boolean stated = false;
        for (String line : texts(card(row))) {
            stated |= line.startsWith("Live location · received ") && line.endsWith("Not updated here.");
        }
        check(stated, texts(card(row)).toString());
    }

    private static void anUnsentOrUnreadOneHasNoCard() {
        NativeInbox.Message gone = place("", false, true);
        check(card((LinearLayout) adapter(gone).getView(0, null, null)) == null, "unsent");
        NativeInbox.Message bare = message("b", NativeInbox.KIND_LOCATION, "", false, false);
        LinearLayout row = (LinearLayout) adapter(bare).getView(0, null, null);
        check(card(row) == null && "Shared a location. Open Messenger to see it."
                .contentEquals(((TextView) row.getChildAt(4)).getText()), "an old row keeps its line");
        NativeInbox.Message wild = place("", false, false);
        wild.place = new String[] {"999999999", "0", "", "", "0"};
        check(card((LinearLayout) adapter(wild).getView(0, null, null)) == null, "out of range is not drawn");
    }

    private static void aPollShowsItsWordsAndNoVoteButtons() {
        NativeInbox.Message row = message("v", NativeInbox.KIND_POLL, "", false, false);
        row.pollText = new String[] {"Which day?", "Friday", "Sunday"};
        LinearLayout shown = (LinearLayout) adapter(row).getView(0, null, null);
        ReadableCard card = card(shown);
        check(texts(card).equals(Arrays.asList("Which day?", "• Friday", "• Sunday", "Votes can’t be shown here.")),
                texts(card).toString());
        check(card.open == null && shown.getChildAt(4).getVisibility() == View.GONE, "nothing to press, no bubble");
        for (int i = 0; i < card.getChildCount(); i++) check(!card.getChildAt(i).isClickable(), "no vote buttons");
    }

    private static void aPollWithCountedVotesShowsThemAndWhoVoted() {
        NativeInbox.Message row = message("v", NativeInbox.KIND_POLL, "", false, false);
        row.pollText = new String[] {"Which day?", "Friday", "Sunday"};
        row.poll = new String[] {"1", "Which day?", "1", "Friday", "1", "2", "2", "You", "Ada", "900", "8",
                "2", "Sunday", "0", "0", "0"};
        ReadableCard card = card((LinearLayout) adapter(row).getView(0, null, null));
        PollChoice friday = (PollChoice) card.getChildAt(1), sunday = (PollChoice) card.getChildAt(2);
        check("Friday, 2 votes, your vote".contentEquals(friday.getContentDescription())
                && "Sunday, 0 votes".contentEquals(sunday.getContentDescription()), "counted");
        check(friday.faces.length == 2 && "Show who voted for Friday, 2 votes".contentEquals(
                friday.who.getContentDescription()), "offered");
        check(friday.who.performClick() && look.asked.size() == 1
                && look.asked.get(0).voters.equals(Arrays.asList("You", "Ada")), "asks who");
        check(!sunday.who.isClickable(), "nobody to name");
        check(!friday.isClickable() && !sunday.isClickable(), "no vote buttons");

        // Counts that are not of these options are not shown.
        row.poll = new String[] {"1", "Which day?", "1", "Friday", "0", "1", "0"};
        check(texts(card((LinearLayout) adapter(row).getView(0, null, null))).contains("Votes can’t be shown here."),
                "a mismatch falls back to the words alone");
    }

    private static void editedListsEarlierTextsOnlyWhereThereAreAny() {
        NativeInbox.Message with = message("e", NativeInbox.KIND_TEXT, "new", true, false);
        with.earlier = 2;
        LinearLayout row = (LinearLayout) adapter(with).getView(0, null, null);
        TextView edited = labelled(row, "Edited");
        check(edited.isClickable() && "Edited. Show edit history".contentEquals(edited.getContentDescription()),
                "offered");
        check(edited.performClick() && look.listed.size() == 1 && look.listed.get(0) == with, "asks for this message");

        NativeInboxAdapter before = adapter(message("o", NativeInbox.KIND_TEXT, "new", true, false));
        LinearLayout reused = (LinearLayout) before.getView(0, row, null);
        TextView plain = labelled(reused, "Edited");
        check(!plain.isClickable() && plain.getContentDescription() == null, "none saved: a label and no more");
        plain.performClick();
        check(look.listed.size() == 1, "and nothing to open");
    }

    /** A long chat of ordinary rows builds none of the new views. */
    private static void aLongChatOfTextBuildsNoCard() {
        NativeInbox.Message[] many = new NativeInbox.Message[1200];
        for (int i = 0; i < many.length; i++) {
            many[i] = message("m" + i, NativeInbox.KIND_TEXT, "sample", i % 10 == 0, false);
        }
        NativeInboxAdapter adapter = adapter(many);
        LinearLayout row = null;
        int cards = 0, views = 0;
        for (int i = 0; i < many.length; i++) {
            row = (LinearLayout) adapter.getView(i, row, null);
            if (card(row) != null) cards++;
            views = Math.max(views, row.getChildCount());
        }
        int first = ((LinearLayout) adapter.getView(0, null, null)).getChildCount();
        check(cards == 0 && views == first, "one recycled row, the same views throughout: " + views + " " + first);
    }

    public static void main(String[] args) {
        aPlaceIsACardThatOpensOnlyOnATap();
        aFileIsACardWithItsNameAndSize();
        lengthsRead();
        typedWordsStayAndALiveOneIsNeverCurrent();
        anUnsentOrUnreadOneHasNoCard();
        aPollShowsItsWordsAndNoVoteButtons();
        aPollWithCountedVotesShowsThemAndWhoVoted();
        editedListsEarlierTextsOnlyWhereThereAreAny();
        aLongChatOfTextBuildsNoCard();
        System.out.println("ReadableRowsViewTest: " + assertions + " assertions passed");
    }
}
