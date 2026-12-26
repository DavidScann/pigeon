package org.messengpui.nativeapp;

import android.graphics.drawable.Drawable;
import android.view.View;
import android.view.ViewGroup;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/** The green dot on a row and on the chat header, the line under the name and the row of active people. */
public final class PresenceViewTest {
    private static final NativeInbox.Message ONE = NativeInboxViewTest.SECOND;
    private static final NativeInbox.Message TWO = NativeInboxViewTest.FIRST;
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    public static void main(String[] args) {
        aDotChangeTouchesItsRowAlone();
        aPinnedMutedRowSaysActiveAfterTheName();
        theActiveRowIsThereOnlyWithSomebody();
        theOpenChatSaysItUnderTheName();
        theRowOfNotesAndStoriesTakesItsPlace();
        theRowsPlaceIsHeldWhileItComes();
        aChatThatMovesIsSeenToMove();
        System.out.println("PASS " + assertions + " presence view assertions.");
    }

    private static void theRowsPlaceIsHeldWhileItComes() {
        android.content.Context context = new android.content.Context();
        List<Stories.Person> nobody = Collections.emptyList();
        List<Stories.Person> one = Collections.singletonList(new Stories.Person("5", "Ann", false, false));
        StoryRow first = new StoryRow(context, Palette.LIGHT, 1, p -> {}, p -> {}, (view, id) -> {});
        first.show(nobody, true);
        check(first.view.getVisibility() == View.GONE, "no place is held for a row that never was");
        context.preferencesForTest.computeIfAbsent("stories", key -> new java.util.HashMap<>()).put("row_tall", "140");
        try {
            StoryRow row = new StoryRow(context, Palette.LIGHT, 1, p -> {}, p -> {}, (view, id) -> {});
            LinearLayout people = (LinearLayout) row.view.getChildAt(0);
            row.show(nobody, true);
            check(row.view.getVisibility() == View.VISIBLE && people.getMinimumHeight() == 140, "as tall as the last time");
            row.show(one, true);
            check(people.getChildCount() == 1 && people.getMinimumHeight() == 140, "and still while the notes come");
            row.show(one, false);
            check(people.getMinimumHeight() == 0, "then as tall as it is");
            row.show(nobody, false);
            check(row.view.getVisibility() == View.GONE, "nobody, no row");
        } finally { context.preferencesForTest.remove("stories"); }
    }

    /** What the signed-in features know of who is active. */
    private static final class Seen implements NativeInboxView.Features {
        final Set<String> active = new HashSet<>();
        String line = "";
        List<Stories.Person> stories;
        final List<String> opened = new ArrayList<>();
        @Override public List<Stories.Person> stories() { return stories; }
        @Override public void openStory(Stories.Person person, List<Stories.Person> row,
                java.util.function.Consumer<String> message) { opened.add(person.id + " of " + row.size()); }
        @Override public void openNote(Stories.Person person, java.util.function.Consumer<String> message) { opened.add("note of " + person.id); }
        final List<java.util.Map<View, Integer>> moves = new ArrayList<>();
        @Override public void reorder(java.util.Map<View, Integer> rows) { moves.add(rows); }
        int minutes = -1;
        List<String> asked;
        @Override public void avatar(TextView view, String thread) {}
        @Override public void openMedia(NativeInbox.Message row) {}
        @Override public void pick(String thread, NativeSendBar bar) {}
        @Override public int accent(String thread) { return Palette.LIGHT.outgoing; }
        @Override public void details(String thread, Runnable refresh, Runnable search) {}
        @Override public void dispose() {}
        @Override public boolean muted(String thread) { return false; }
        @Override public boolean activeNow(String thread) { return active.contains(thread); }
        @Override public int activeMinutes(String thread) { return activeNow(thread) ? 0 : minutes; }
        @Override public String lastActive(String thread) { return line; }
        @Override public void statusMoved(java.util.function.Supplier<List<String>> shown) { asked = shown.get(); }
    }

    private static final class Screen implements AutoCloseable {
        final Seen seen = new Seen();
        final NativeInboxViewTest.ScriptedSender session = new NativeInboxViewTest.ScriptedSender();
        final NativeInboxViewTest.Inbox h;

        Screen(String[] active, NativeInbox.Message... chats) {
            Collections.addAll(seen.active, active);
            NativeInboxViewTest.senderForNext = session;
            NativeInboxViewTest.featuresForNext = seen;
            try {
                h = new NativeInboxViewTest.Inbox();
                h.complete(null, null, NativeInboxViewTest.page(null, chats));
            } finally {
                NativeInboxViewTest.senderForNext = null;
                NativeInboxViewTest.featuresForNext = null;
            }
        }

        /** A row of the list, standing on screen beside the first one the double makes up. */
        LinearLayout onScreen(int position) {
            LinearLayout row = h.row(position, null);
            h.rows.showNextRowForTest(row);
            return row;
        }

        void open(NativeInbox.Message chat) {
            h.row(0, null).performClick();
            h.drain();
            h.complete(chat.threadId, null, new NativeInbox.Page(new NativeInbox.Message[] {chat}, null, null, 0));
            if (!session.checks.isEmpty()) session.checks.remove(0).accept(NativeSendFlow.Kind.PLAIN);
            h.drain();
        }

        /** The row of active people, under the search box. */
        HorizontalScrollView people() {
            ViewGroup searching = (ViewGroup) NativeInboxViewTest.part(h.rootView, 1);
            for (int i = 0; i < searching.getChildCount(); i++)
                if (searching.getChildAt(i) instanceof HorizontalScrollView)
                    return (HorizontalScrollView) searching.getChildAt(i);
            throw new AssertionError("no row for active people");
        }

        List<String> names() {
            ViewGroup column = (ViewGroup) people().getChildAt(0);
            List<String> found = new ArrayList<>();
            for (int i = 0; i < column.getChildCount(); i++)
                found.add(column.getChildAt(i).getContentDescription().toString());
            return found;
        }

        @Override public void close() { h.close(); }
    }

    private static Drawable dot(LinearLayout row) { return row.getChildAt(0).getForeground(); }

    private static String said(View row) { return row.getContentDescription().toString(); }

    private static void aChatThatMovesIsSeenToMove() {
        try (Screen s = new Screen(new String[0], ONE, TWO)) {
            LinearLayout second = s.onScreen(1);
            View first = s.h.rows.getChildAt(0);
            second.setTop(first.getTop() + 90);
            android.view.ViewTreeObserver tree = s.h.rows.getViewTreeObserver();
            s.h.controller.refreshInPlace(s.h.controller.state(), NativeInboxController.DEFAULT_PAGE_SIZE);
            s.h.complete(null, null, NativeInboxViewTest.page(null, ONE, TWO));
            tree.preDrawForTest();
            check(s.seen.moves.isEmpty(), "chats that stay where they are do not move");
            s.h.controller.refreshInPlace(s.h.controller.state(), NativeInboxController.DEFAULT_PAGE_SIZE);
            s.h.complete(null, null, NativeInboxViewTest.page(null, TWO, ONE));
            tree.preDrawForTest();
            check(s.seen.moves.size() == 1, "a new order is one movement: " + s.seen.moves.size());
            check(s.seen.moves.get(0).get(first) == 90 && s.seen.moves.get(0).get(second) == -90,
                    "each from where it stood: " + s.seen.moves);
            tree.preDrawForTest();
            check(s.seen.moves.size() == 1, "and the next frame starts none");
        }
    }

    private static void aDotChangeTouchesItsRowAlone() {
        try (Screen s = new Screen(new String[0], ONE, TWO)) {
            LinearLayout first = s.h.row(0, null), second = s.onScreen(1);
            String quiet = said(second), name = NativeWebInbox.title(TWO);
            check(dot(first) == null && dot(second) == null && !quiet.contains("active now"), "nobody is active");

            // Binding a row writes its words again, over this mark.
            TextView excerpt = (TextView) ((ViewGroup) ((ViewGroup) second.getChildAt(1)).getChildAt(1)).getChildAt(0);
            excerpt.setText("left alone");
            s.seen.active.add(TWO.threadId);
            s.h.view.refreshSend();
            check(s.seen.asked.equals(Collections.singletonList(TWO.threadId)),
                    "the chats on screen are what is asked about: " + s.seen.asked);
            check(dot(second) instanceof PresenceDot, "the dot comes");
            check(said(second).equals(quiet.replaceFirst(java.util.regex.Pattern.quote(name), name + ", active now")),
                    "and is said after the name: " + said(second));
            check("left alone".contentEquals(excerpt.getText()), "without the row being bound again");
            check(dot(first) == null, "the other row stays");

            Drawable same = dot(second);
            String words = said(second);
            s.h.view.refreshSend();
            check(dot(second) == same && said(second).equals(words), "a poll with nothing new changes nothing");

            s.seen.active.clear();
            s.h.view.refreshSend();
            check(dot(second) == null && said(second).equals(quiet), "and goes: " + said(second));

            // Within the hour a badge says how long ago, and moves with the minutes.
            s.seen.minutes = 1;
            s.h.view.refreshSend();
            check(((AgoBadge) dot(second)).words.equals("1m") && said(second).contains(name + ", active 1 minute ago"),
                    "one minute: " + said(second));
            s.seen.minutes = 25;
            s.h.view.refreshSend();
            check(((AgoBadge) dot(second)).words.equals("25m") && said(second).equals(quiet.replaceFirst(
                    java.util.regex.Pattern.quote(name), name + ", active 25 minutes ago")), "later: " + said(second));
            s.seen.minutes = -1;
            s.h.view.refreshSend();
            check(dot(second) == null && said(second).equals(quiet), "after an hour nothing is said");

            // A recycled row takes the state of the chat it now shows.
            s.seen.active.add(ONE.threadId);
            LinearLayout reused = (LinearLayout) s.h.adapter.getView(0, second, s.h.rows);
            check(reused == second && dot(reused) instanceof PresenceDot, "bound active");
            reused = (LinearLayout) s.h.adapter.getView(1, second, s.h.rows);
            check(dot(reused) == null && said(reused).equals(quiet), "bound to someone else: " + said(reused));
        }
    }

    private static void aPinnedMutedRowSaysActiveAfterTheName() {
        NativeInbox.Message pinned = new NativeInbox.Message("p", "pinned", "peer", "words", 9);
        pinned.chatPinned = true;
        try (Screen s = new Screen(new String[] {"pinned"}, pinned, TWO)) {
            String name = NativeWebInbox.title(pinned);
            LinearLayout row = s.onScreen(0);
            check(dot(row) instanceof PresenceDot && said(row).startsWith(name + ", active now. Pinned"),
                    "as bound: " + said(row));
        }
    }

    private static void theActiveRowIsThereOnlyWithSomebody() {
        try (Screen s = new Screen(new String[0], ONE, TWO)) {
            s.h.view.refreshSend();
            check(s.people().getVisibility() == View.GONE, "no row for nobody");
            s.seen.active.add(TWO.threadId);
            s.h.view.refreshSend();
            check(s.people().getVisibility() == View.VISIBLE && s.names().equals(Collections.singletonList(
                    NativeWebInbox.title(TWO) + ", active now")), "one person: " + s.names());
            View kept = ((ViewGroup) s.people().getChildAt(0)).getChildAt(0);
            s.h.view.refreshSend();
            check(((ViewGroup) s.people().getChildAt(0)).getChildAt(0) == kept, "not built again each poll");
            s.seen.active.add(ONE.threadId);
            s.h.view.refreshSend();
            check(s.names().size() == 2 && s.names().get(0).equals(NativeWebInbox.title(ONE) + ", active now"),
                    "in the list's order: " + s.names());

            // A search shows what was found, with no one above it.
            s.h.search.typeForTest("zo");
            s.h.drain();
            s.h.complete(null, null, NativeInboxViewTest.page(null, ONE));
            s.h.view.refreshSend();
            check(s.people().getVisibility() == View.GONE, "not over search results");
            s.h.search.typeForTest("");
            s.h.drain();
            s.h.complete(null, null, NativeInboxViewTest.page(null, ONE, TWO));
            check(s.people().getVisibility() == View.VISIBLE, "back with the list, before any poll");

            s.h.view.showList(NativeInboxController.ThreadList.ARCHIVED);
            s.h.drain();
            s.h.complete(null, null, NativeInboxViewTest.page(null, ONE));
            s.h.view.refreshSend();
            check(s.people().getVisibility() == View.GONE, "not over another list");
        }
        try (Screen s = new Screen(new String[] {TWO.threadId}, ONE, TWO)) {
            ((ViewGroup) s.people().getChildAt(0)).getChildAt(0).performClick();
            s.h.drain();
            s.h.complete(TWO.threadId, null, new NativeInbox.Page(new NativeInbox.Message[] {TWO}, null, null, 0));
            check(s.h.face.getForeground() instanceof PresenceDot, "a tap opens that chat");
            s.seen.active.clear();
            s.h.view.back();
            s.h.drain();
            s.h.view.refreshSend();
            check(s.people().getVisibility() == View.GONE && s.h.face.getForeground() == null,
                    "gone once they are not active");
        }
    }

    private static void theOpenChatSaysItUnderTheName() {
        try (Screen s = new Screen(new String[0], ONE, TWO)) {
            s.open(ONE);
            s.h.view.refreshSend();
            check(s.seen.asked.equals(Collections.singletonList(ONE.threadId)), "the open chat is asked about");
            check(s.h.face.getForeground() == null, "no dot yet");

            s.seen.active.add(ONE.threadId);
            s.seen.line = "Active now";
            s.h.view.refreshSend();
            check(s.h.face.getForeground() instanceof PresenceDot, "a dot on the header's picture");
            check(s.h.banner.getText().toString().startsWith("Active now"), "the line: " + s.h.banner.getText());

            s.seen.active.clear();
            s.seen.line = "Active 5 minutes ago";
            s.h.view.refreshSend();
            check(s.h.face.getForeground() == null, "the dot goes");
            check(s.h.banner.getText().toString().startsWith("Active 5 minutes ago"),
                    "the line follows: " + s.h.banner.getText());

            s.seen.line = "";
            s.h.view.refreshSend();
            check(!s.h.banner.getText().toString().contains("Active"), "and can go: " + s.h.banner.getText());
        }
    }

    private static void theRowOfNotesAndStoriesTakesItsPlace() {
        try (Screen s = new Screen(new String[] {TWO.threadId}, ONE, TWO)) {
            check(s.people().getVisibility() == View.VISIBLE, "active people while it is off");
            List<Stories.Person> tray = Stories.people(new String[] {"71\tAn\t1\t0", "72\tBo\t0\t0", "73\tCy\t1\t1"});
            Stories.fill(Arrays.asList(tray.get(0), tray.get(2)), new String[] {"71\tA\t5\t0\t1\tnote\tSong\tBand\t\t",
                    "73\tB\t5\t1\t0\tphoto\t\t\t\t"}, Collections.emptySet());
            s.seen.stories = tray;
            s.h.view.presenceChanged();
            check(s.people().getVisibility() == View.GONE, "one row, not two");
            HorizontalScrollView row = (HorizontalScrollView) ((ViewGroup) s.people().getParent()).getChildAt(
                    ((ViewGroup) s.people().getParent()).indexOfChild(s.people()) + 1);
            LinearLayout all = (LinearLayout) row.getChildAt(0);
            List<String> said = new ArrayList<>();
            for (int i = 0; i < all.getChildCount(); i++) said.add(all.getChildAt(i).getContentDescription().toString());
            check(row.getVisibility() == View.VISIBLE && said.equals(Arrays.asList("An", "Cy, story",
                    NativeWebInbox.title(TWO) + ", active now")), "the closest first, and who is active: " + said);
            View kept = all.getChildAt(0);
            s.h.view.presenceChanged();
            check(all.getChildAt(0) == kept, "not built again each poll");
            kept.performClick();
            check(s.seen.opened.equals(Collections.singletonList("71 of 3")), "a tap opens it: " + s.seen.opened);
            ViewGroup picture = (ViewGroup) ((ViewGroup) kept).getChildAt(0);
            View strip = picture.getChildAt(picture.getChildCount() - 1);
            check(strip.getContentDescription().toString().equals("An, note: \u266a Song \u00b7 Band"), "the note says what it is");
            strip.performClick();
            check(s.seen.opened.get(1).equals("note of 71"), "and has a tap of its own: " + s.seen.opened);
            check(((ListStage) s.h.rootView.getChildAt(0)).floats, "all of it goes up with the chats");
            s.seen.stories = null;
            s.h.view.presenceChanged();
            check(row.getVisibility() == View.GONE && s.people().getVisibility() == View.VISIBLE, "turned off, the old row is back");
        }
    }
}
