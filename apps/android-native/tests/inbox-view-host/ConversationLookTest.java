package org.messengpui.nativeapp;

import android.content.Context;
import android.content.res.Configuration;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.InsetDrawable;
import android.view.MotionEvent;
import android.view.View;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.WeakHashMap;

import org.messengpui.nativeapp.NativeInboxCompose.Reply;

/**
 * How an open chat's rows look: sender pictures, quoted replies, reactions, unsent messages and the poll
 * card. Made-up names and text only. Nothing here measures a real screen.
 */
public final class ConversationLookTest {
    private static final String OWNER = "owner", GROUP = "group";
    private static final long MINUTE = 60_000;
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    /** Pictures as {@code ChatMedia} hands them out: painted now when known, else when they arrive. */
    private static final class Look implements NativeInboxView.Features {
        final Map<TextView, String> waiting = new WeakHashMap<>();
        final Map<String, Drawable> pictures = new HashMap<>();
        final List<NativeInbox.Message> reactors = new ArrayList<>();
        /** The originals asked for as small pictures, by the view that shows them. */
        final List<String> quoted = new ArrayList<>();

        @Override public boolean preview(ImageView view, NativeInbox.Message row, int maxWidthPx, long stamp) {
            if (!(view instanceof QuotedPicture)) return false;
            quoted.add(row.threadId + "/" + row.id + "/" + row.kind + "/" + maxWidthPx);
            return true;
        }

        @Override public void avatar(TextView view, String key) {
            if (key == null) {
                waiting.remove(view);
                return;
            }
            waiting.put(view, key);
            if (pictures.containsKey(key)) paint(view, pictures.get(key));
        }

        void arrive(String key, Drawable picture) {
            pictures.put(key, picture);
            for (Map.Entry<TextView, String> entry : waiting.entrySet()) {
                if (key.equals(entry.getValue())) paint(entry.getKey(), picture);
            }
        }

        private static void paint(TextView view, Drawable picture) {
            view.setText("");
            view.setBackground(picture);
        }

        @Override public void showReactions(NativeInbox.Message message) { reactors.add(message); }
        final List<String> people = new ArrayList<>();
        @Override public void person(View picture, String id, String name, String thread) { people.add(id + " " + name); }
        @Override public void openMedia(NativeInbox.Message row) {}
        @Override public void pick(String thread, NativeSendBar bar) {}
        @Override public int accent(String thread) { return Palette.LIGHT.outgoing; }
        @Override public void details(String thread, Runnable refresh, Runnable search) {}
        @Override public void dispose() {}
    }

    /** A signed-in chat's rows, addressed oldest first as they are on screen. */
    private static final class Chat {
        final Look look = new Look();
        final List<Reply> opened = new ArrayList<>();
        final List<NativeInbox.Message> held = new ArrayList<>();
        final NativeInboxAdapter adapter = new NativeInboxAdapter(new Context(), 1f, m -> {}, p -> {}, m -> held.add(m),
                opened::add);

        Chat(Palette palette, String anchor, NativeInbox.Message... oldestFirst) {
            adapter.features = look;
            adapter.palette = palette;
            adapter.showWebThreads(row -> OWNER.equals(row.senderId), OWNER::equals);
            List<NativeInbox.Message> received = new ArrayList<>(Arrays.asList(oldestFirst));
            Collections.reverse(received);
            adapter.submit(NativeInboxController.Screen.HISTORY, received, anchor,
                    Collections.<NativeInboxCompose.Pending>emptyList());
        }

        Chat(NativeInbox.Message... oldestFirst) { this(Palette.LIGHT, null, oldestFirst); }

        LinearLayout row(int position) { return row(position, null); }

        LinearLayout row(int position, LinearLayout recycled) {
            return (LinearLayout) adapter.getView(position, recycled, null);
        }
    }

    private static TextView identity(LinearLayout row) { return (TextView) row.getChildAt(1); }
    private static TextView quote(LinearLayout row) { return (TextView) row.getChildAt(2); }
    private static TextView body(LinearLayout row) { return (TextView) row.getChildAt(4); }
    private static TextView last(LinearLayout row, int back) { return (TextView) row.getChildAt(row.getChildCount() - back); }
    private static TextView face(LinearLayout row) { return last(row, 6); }
    private static TextView pill(LinearLayout row) { return last(row, 5); }
    private static LinearLayout.LayoutParams place(View view) { return (LinearLayout.LayoutParams) view.getLayoutParams(); }
    private static GradientDrawable shape(View view) { return (GradientDrawable) view.getBackground(); }

    private static NativeInbox.Message said(String id, String sender, String name, long at, String body) {
        return message(id, sender, name, at, body, false, null, null, null);
    }

    private static NativeInbox.Message message(String id, String sender, String name, long at, String body,
            boolean unsent, String reactions, String mine, Reply reply) {
        return new NativeInbox.Message(id, GROUP, sender, body, at, null, null, null, false, -1, name, false,
                NativeInbox.KIND_TEXT, false, unsent, reactions, reply, false, mine);
    }

    private static NativeInbox.Message line(String id, long at) {
        return new NativeInbox.Message(id, GROUP, "ada", "Ada named the group.", at, null, null, null, false, -1,
                "Ada", false, NativeInbox.KIND_EVENT, false, false, null);
    }

    /** Ada twice, Bo, the account, Ada after a gap, Ada before an event line, and Ada after it. */
    private static Chat group() {
        return new Chat(
                said("1", "ada", "Ada", 0, "one"),
                said("2", "ada", "Ada", MINUTE, "two"),
                said("3", "bo", "Bo", 2 * MINUTE, "three"),
                said("4", OWNER, null, 3 * MINUTE, "four"),
                said("5", "ada", "Ada", 4 * MINUTE, "five"),
                said("6", "ada", "Ada", 9 * MINUTE, "six"),
                line("7", 10 * MINUTE),
                said("8", "ada", "Ada", 11 * MINUTE, "eight"));
    }

    private static void senderPicturesEndEachRun() {
        Chat chat = group();
        int[] shown = {1, 2, 4, 5, 7};
        for (int position : new int[] {0, 1, 2, 3, 4, 5, 7}) {
            LinearLayout row = chat.row(position);
            boolean expected = Arrays.binarySearch(shown, position) >= 0;
            check((face(row).getVisibility() == View.VISIBLE) == expected, "picture ends a run, row " + position);
            boolean own = position == 3;
            // Our own end close to the edge, as in Messenger.
            check(row.getPaddingStart() == (own ? 16 : 52) && row.getPaddingEnd() == (own ? 8 : 16),
                    "received rows keep the picture's room, row " + position);
        }
        TextView face = face(chat.row(1));
        check("A".contentEquals(face.getText()) && shape(face).fillForTest() == NativeInboxAdapter.avatarColor("ada"),
                "the initial on the person's color");
        check(face.getImportantForAccessibility() == View.IMPORTANT_FOR_ACCESSIBILITY_NO
                && face.getContentDescription() == null, "TalkBack passes the picture by");
        face.performClick();
        check(chat.look.people.toString().equals("[ada Ada]"), "a tap opens its person: " + chat.look.people);
        check(place(face).width == 28 && place(face).height == 28 && place(face).topMargin == -28
                && place(face).getMarginStart() == -36, "it sits in the start padding and adds no height");
        check("c:ada".equals(chat.look.waiting.get(face)), "asked by the sender's ID");
        LinearLayout stamped = chat.row(0);
        check(((TextView) stamped.getChildAt(0)).getPaddingEnd() == 36, "the time stays centred");

        // A one-to-one chat shows the other person's picture too, the header's one where the ID is the chat's.
        NativeInbox.Message direct = new NativeInbox.Message("d", "mai", "mai", "hi", 0, null, null, null, false,
                -1, "Mai", false, NativeInbox.KIND_TEXT, false, false, null);
        Chat plain = new Chat(direct);
        LinearLayout row = plain.row(0);
        check(face(row).getVisibility() == View.VISIBLE && "mai".equals(plain.look.waiting.get(face(row))),
                "one-to-one uses the chat's picture");
    }

    private static void recycledRowsNeverShowAnotherPerson() {
        Chat chat = group();
        Drawable ada = new Drawable(), bo = new Drawable();
        chat.look.pictures.put("c:ada", ada);
        LinearLayout row = chat.row(1);
        TextView face = face(row);
        check(face.getBackground() == ada && face.getText().length() == 0, "a saved picture paints at once");
        chat.row(2, row);
        check(face.getBackground() != ada && "B".contentEquals(face.getText())
                && shape(face).fillForTest() == NativeInboxAdapter.avatarColor("bo") && "c:bo".equals(chat.look.waiting.get(face)),
                "the recycled row starts from the new sender's initial");
        face.performClick();
        check(chat.look.people.toString().startsWith("[bo "), "and opens the new sender: " + chat.look.people);
        chat.look.arrive("c:ada", ada);
        check(face.getBackground() != ada, "a late picture of the old sender is not painted");
        chat.look.arrive("c:bo", bo);
        check(face.getBackground() == bo, "the new sender's late picture is painted");
        // A row without a picture asks for none, so nothing lands on it later.
        chat.row(0, row);
        check(face.getVisibility() == View.GONE && !chat.look.waiting.containsKey(face), "a hidden picture waits for nothing");
        chat.row(1, row);
        chat.row(3, row);
        check(face.getVisibility() == View.GONE && !chat.look.waiting.containsKey(face), "an own row lets go");
        // A removed picture gives way to the initial the next time the row is bound.
        chat.look.pictures.remove("c:ada");
        chat.row(1, row);
        check(face.getBackground() instanceof GradientDrawable && "A".contentEquals(face.getText()),
                "a removed picture leaves the initial");
    }

    private static Reply to(String sender, String name, String excerpt) { return new Reply("target", sender, excerpt, name); }

    private static NativeInbox.Message answer(String sender, String name, Reply reply) {
        return message("r", sender, name, MINUTE, "yes", false, null, null, reply);
    }

    private static void quotedRepliesSayWhoAnsweredWhom() {
        String[][] cases = {
            {"ada", OWNER, null, "Ada replied to you"},
            {"ada", "ada", "Ada", "Ada replied to themself"},
            {"ada", "bo", "Bo", "Ada replied to Bo"},
            {"ada", "gone", null, "Ada replied to a message"},
            {OWNER, OWNER, null, "You replied to yourself"},
            {OWNER, "bo", "Bo", "You replied to Bo"},
        };
        for (String[] one : cases) {
            boolean own = OWNER.equals(one[0]);
            Chat chat = new Chat(answer(one[0], own ? null : "Ada", to(one[1], one[2], "first\nsecond")));
            LinearLayout row = chat.row(0);
            check(("↪ " + one[3]).contentEquals(identity(row).getText()) && identity(row).getVisibility() == View.VISIBLE,
                    one[3]);
            check(quote(row).getVisibility() == View.VISIBLE && "first second".contentEquals(quote(row).getText()),
                    "quoted text on the bubble behind");
            check(("Open original message. " + one[3] + ". first second").contentEquals(quote(row).getContentDescription()),
                    "TalkBack reads who, whom and what once");
            check(identity(row).getImportantForAccessibility() == View.IMPORTANT_FOR_ACCESSIBILITY_NO
                    && !identity(row).isFocusable() && quote(row).isFocusable(), "one stop for the quote");
            check(quote(row).performClick() && identity(row).performClick() && chat.opened.size() == 2,
                    "both lead to the original");
            check(quote(row).performLongClick() && identity(row).performLongClick() && chat.opened.size() == 2
                    && chat.held.size() == 2 && "r".equals(chat.held.get(0).id), "a long press is about the reply");
            check(shape(quote(row)).fillForTest() == Palette.LIGHT.quote && quote(row).getCurrentTextColor() == Palette.LIGHT.muted
                    && quote(row).getMaxLines() == 3 && place(quote(row)).bottomMargin == -8, "muted, behind the reply");
            check(shape(body(row)).strokeWidthForTest() == 2
                    && shape(body(row)).strokeColorForTest() == Palette.LIGHT.background, "the reply stands off the quote");
        }
        Chat empty = new Chat(answer("ada", "Ada", to("bo", "Bo", "")));
        check("Attachment".contentEquals(quote(empty.row(0)).getText()), "an original without words");

        // A picture shows itself instead of being named, and is named after all where it cannot be had.
        Chat pictured = new Chat(answer(OWNER, null, to("bo", "Bo", NativeInbox.Message.placeholder(NativeInbox.KIND_IMAGE) + "\nlook")));
        LinearLayout small = pictured.row(0);
        check(small.getChildAt(3) instanceof QuotedPicture && quote(small).getVisibility() == View.GONE
                && small.getChildAt(3).getVisibility() == View.VISIBLE, "the photo that was answered");
        check(pictured.look.quoted.equals(Arrays.asList(GROUP + "/target/" + NativeInbox.KIND_IMAGE + "/120")), "that photo: " + pictured.look.quoted);
        check(small.getChildAt(3).performClick() && pictured.opened.size() == 1, "it leads to the original");
        ((QuotedPicture) small.getChildAt(3)).unavailable();
        check(quote(small).getVisibility() == View.VISIBLE && small.getChildAt(3).getVisibility() == View.GONE, "its name without it");
        check(QuotedPicture.original(to("bo", "Bo", "Photo"), null, GROUP) == null
                && QuotedPicture.original(new Reply("", "bo", NativeInbox.Message.placeholder(NativeInbox.KIND_IMAGE), "Bo"), null, GROUP) == null,
                "words, and an original that is not here, have no picture");

        // The server's copy of an original that is not saved here can be read, but leads nowhere.
        Chat copy = new Chat(answer("ada", "Ada", new Reply("", "bo", "first", "Bo")));
        LinearLayout told = copy.row(0);
        check("↪ Ada replied to Bo".contentEquals(identity(told).getText()) && "first".contentEquals(quote(told).getText())
                && !quote(told).isClickable() && !identity(told).isClickable() && !quote(told).isFocusable()
                && "Reply. Ada replied to Bo. first".contentEquals(quote(told).getContentDescription()), "a quote without its original");
        NativeInbox.Message story = answer("ada", "Ada", new Reply("", "", "", null));
        story.replyLine = "Ada replied to your story";
        LinearLayout storied = new Chat(story).row(0);
        check("↪ Ada replied to your story".contentEquals(identity(storied).getText())
                && "Attachment".contentEquals(quote(storied).getText()), "a story has the server's heading");

        // A forwarded message says who sent it on, in place of the name alone.
        for (String[] one : new String[][] {{"ada", "Ada", "Ada forwarded a message"}, {OWNER, null, "You forwarded a message"}}) {
            NativeInbox.Message on = answer(one[0], one[1], null);
            on.forwarded = true;
            Chat chat = new Chat(on.with(null, null));
            check(one[2].contentEquals(identity(chat.row(0)).getText())
                    && identity(chat.row(0)).getVisibility() == View.VISIBLE, one[2]);
        }

        // A window around a message reads as the chat does, quotes included.
        Chat context = new Chat(Palette.LIGHT, "r", answer("ada", "Ada", to("bo", "Bo", "first")));
        LinearLayout found = context.row(0);
        check("↪ Ada replied to Bo".contentEquals(identity(found).getText()), "a found reply has no extra line");
        check(quote(found).isClickable() && quote(found).performClick() && context.opened.size() == 1,
                "its quote leads on");
        check(quote(found).performLongClick() && context.held.size() == 1, "and a long press is about the reply");

        // An unavailable or unsent original comes with no reply: nothing is quoted, also on a recycled row.
        Chat gone = new Chat(said("1", "bo", "Bo", 0, "plain"), answer("ada", "Ada", to("bo", "Bo", "first")));
        LinearLayout recycled = gone.row(0, gone.row(1));
        check(quote(recycled).getVisibility() == View.GONE && quote(recycled).getText().length() == 0
                && quote(recycled).getContentDescription() == null && !quote(recycled).isClickable(), "no quote");
        check("Bo".contentEquals(identity(recycled).getText()) && !identity(recycled).isClickable()
                && identity(recycled).getImportantForAccessibility() == View.IMPORTANT_FOR_ACCESSIBILITY_AUTO,
                "the name line is a name line again");
        check(shape(body(recycled)).strokeWidthForTest() == 0, "no ring without a quote");
    }

    private static void reactionsAreOnePill() {
        NativeInbox.Message others = message("a", "ada", "Ada", 0, "one", false, "👍 2  😂 1", null, null);
        NativeInbox.Message mine = message("b", OWNER, null, MINUTE, "two", false, "❤️ 3", "❤️", null);
        Chat chat = new Chat(others, mine);
        LinearLayout row = chat.row(0);
        TextView pill = pill(row);
        check(pill.getVisibility() == View.VISIBLE && "👍 2  😂 1".contentEquals(pill.getText()), "one view for all of them");
        check(pill.getCurrentTextColor() == Palette.LIGHT.ink && place(pill).topMargin == -8
                && place(pill).width == -2 && place(pill).getMarginStart() == 8, "a small pill over the bubble's edge");
        check(pill.performLongClick() && chat.held.size() == 1 && chat.look.reactors.isEmpty(),
                "a long press on the reactions is about the message");
        GradientDrawable drawn = (GradientDrawable) ((InsetDrawable) pill.getBackground()).getDrawable();
        check(drawn.fillForTest() == Palette.LIGHT.background && drawn.strokeColorForTest() == Palette.LIGHT.divider
                && drawn.strokeWidthForTest() == 1, "outlined against the chat");
        check("Reactions: 👍 2  😂 1. Show who reacted".contentEquals(pill.getContentDescription()) && pill.isFocusable()
                && pill.performClick() && chat.look.reactors.equals(Collections.singletonList(others)),
                "the same tap and words");
        chat.row(1, row);
        check(drawn.fillForTest() == Palette.LIGHT.chip && drawn.strokeColorForTest() == Palette.LIGHT.linkStrong
                && "Reactions: ❤️ 3. You reacted ❤️. Show who reacted".contentEquals(pill.getContentDescription()),
                "my own reaction marks the pill");
    }

    private static void unsentMessagesAreOutlines() {
        Chat chat = new Chat(
                message("a", "ada", "Ada", 0, "", true, "👍 1", null, to("bo", "Bo", "old")),
                message("b", OWNER, null, MINUTE, "", true, null, null, null),
                said("c", OWNER, null, 2 * MINUTE, "back to normal"));
        LinearLayout row = null;
        for (int position : new int[] {0, 1}) {
            row = chat.row(position, row);
            TextView text = body(row);
            check(shape(text).fillForTest() == 0 && shape(text).strokeWidthForTest() == 1
                    && shape(text).strokeColorForTest() == Palette.LIGHT.divider, "an outline with no fill");
            check(text.getTypeface().getStyle() == Typeface.ITALIC
                    && text.getCurrentTextColor() == Palette.LIGHT.muted, "muted italic words");
            check(quote(row).getVisibility() == View.GONE && pill(row).getVisibility() == View.GONE,
                    "nothing of the old message around it");
        }
        chat.row(2, row);
        check(body(row).getTypeface().getStyle() == Typeface.NORMAL && shape(body(row)).strokeWidthForTest() == 0
                && shape(body(row)).fillForTest() == Palette.LIGHT.outgoing
                && body(row).getCurrentTextColor() == 0xffffffff, "a recycled bubble is filled again");
    }

    private static void darkModeUsesDarkColors() {
        Chat chat = new Chat(Palette.DARK, null,
                message("a", "ada", "Ada", 0, "yes", false, "👍 1", null, to("bo", "Bo", "first")),
                message("b", "bo", "Bo", MINUTE, "", true, null, null, null));
        LinearLayout row = chat.row(0);
        check(shape(quote(row)).fillForTest() == Palette.DARK.quote && quote(row).getCurrentTextColor() == Palette.DARK.muted,
                "quote in the dark");
        GradientDrawable drawn = (GradientDrawable) ((InsetDrawable) pill(row).getBackground()).getDrawable();
        check(drawn.fillForTest() == Palette.DARK.background && pill(row).getCurrentTextColor() == Palette.DARK.ink,
                "pill in the dark");
        check(shape(body(row)).strokeColorForTest() == Palette.DARK.background, "the ring is the dark ground");
        LinearLayout unsent = chat.row(1);
        check(shape(body(unsent)).strokeColorForTest() == Palette.DARK.divider
                && body(unsent).getCurrentTextColor() == Palette.DARK.muted, "outline in the dark");
        StateMark mark = mark(new Chat(Palette.DARK, null, ours("c", 1, true, false)).row(0));
        mark.layout(0, 0, 14, 14);
        check(drawn(mark).contains("line " + Integer.toHexString(Palette.DARK.background) + ";"),
                "the check of a filled mark is in the dark ground");
    }

    private static void touch(LinearLayout row, int action, float x, long at) {
        row.dispatchTouchEvent(new MotionEvent(action, x, 40, at, 1));
    }

    private static void rightToLeftMovesTheWholeReply() {
        Chat chat = new Chat(message("a", "ada", "Ada", 0, "yes", false, "👍 1", null, to("bo", "Bo", "first")));
        List<NativeInbox.Message> replied = new ArrayList<>();
        chat.adapter.swipeReplies(message -> 1, replied::add);
        LinearLayout row = chat.row(0);
        row.setLayoutDirection(View.LAYOUT_DIRECTION_RTL);
        // The row is padded and the picture placed by start and end, which Android mirrors.
        check(row.getPaddingStart() == 52 && place(face(row)).getMarginStart() == -36, "mirrored by the framework");
        check(identity(row).getTextAlignment() == View.TEXT_ALIGNMENT_VIEW_START, "a name keeps to its picture's side");
        body(row).setTop(0);
        touch(row, MotionEvent.ACTION_DOWN, 100, 0);
        touch(row, MotionEvent.ACTION_MOVE, 20, 50);
        check(body(row).getTranslationX() < 0 && quote(row).getTranslationX() == body(row).getTranslationX()
                && pill(row).getTranslationX() == body(row).getTranslationX() && face(row).getTranslationX() == 0,
                "quote and reactions move with the bubble, the picture stays");
        touch(row, MotionEvent.ACTION_UP, 20, 100);
        android.animation.ValueAnimator.lastForTest.advanceForTest(1);
        check(replied.size() == 1 && quote(row).getTranslationX() == 0 && pill(row).getTranslationX() == 0,
                "and return with it");
    }

    private static void onlyTheMessageIsDraggedToAnswerIt() {
        Chat chat = new Chat(said("a", "ada", "Ada", 0, "yes"));
        List<NativeInbox.Message> replied = new ArrayList<>();
        chat.adapter.swipeReplies(message -> 1, replied::add);
        LinearLayout row = chat.row(0);
        body(row).layout(52, 20, 112, 60);
        for (float from : new float[] {30, 200}) {
            touch(row, MotionEvent.ACTION_DOWN, from, 0);
            touch(row, MotionEvent.ACTION_MOVE, from + 80, 50);
            check(body(row).getTranslationX() == 0, "the ground beside it does not drag it, from " + from);
            touch(row, MotionEvent.ACTION_UP, from + 80, 100);
        }
        check(replied.isEmpty(), "nor answer it");
        touch(row, MotionEvent.ACTION_DOWN, 116, 0);
        touch(row, MotionEvent.ACTION_MOVE, 196, 50);
        touch(row, MotionEvent.ACTION_UP, 196, 100);
        check(replied.size() == 1, "a short one is caught a little beside it too");
        check(place(identity(row)).width == -2, "the name is as wide as its words");
    }

    private static void pollCardFitsLargeTextAndWideScreens() {
        Configuration.current = new Configuration();
        Configuration.current.fontScale = 2;
        try {
            PollFlow marked = quiet();
            Polls.Poll lunch = Polls.parse(new String[] {"7", "Lunch?", "1", "Soup", "0", "2", "1", "Ada", "ada"});
            PollChoice.Faces ada = (face, id, name, thread) -> {
                if (id != null) check("ada".equals(id) && "Ada".equals(name) && GROUP.equals(thread), "who voted");
            };
            int[] opened = new int[1];
            PollCard card = new PollCard(new Context(), Palette.LIGHT, GROUP, lunch, marked, ada, 0xff0060df, () -> opened[0]++);
            PollChoice soup = (PollChoice) card.getChildAt(2);
            check(!soup.isClickable() && !soup.who.isClickable() && soup.faces.length == 1 && soup.bar.share == 1000,
                    "the card only shows the votes");
            TextView vote = (TextView) card.getChildAt(card.getChildCount() - 1);
            vote.performClick();
            check("Vote".contentEquals(vote.getText()) && opened[0] == 1 && !marked.sending(7), "its button opens the sheet");
            PollSheet sheet = new PollSheet(new Context(), Palette.LIGHT, GROUP, lunch, marked, ada, 0xff0060df, () -> {}, (field, on) -> {});
            check(!sheet.vote.isEnabled(), "nothing to send yet");
            sheet.options.getChildAt(0).performClick();
            sheet.render();
            soup = (PollChoice) sheet.options.getChildAt(0);
            check(soup.isSelected() && soup.who.isClickable() && sheet.vote.isEnabled(), "marked, and can be sent");
            check(soup.getChildAt(0).getMinimumHeight() == 48 && soup.who.getMinimumHeight() == 48, "large enough to press");
            soup.who.performClick();
            check(sheet.options.getChildCount() == 3, "Ada and one more under the option");
            for (TextView button : new TextView[] {vote, sheet.vote}) {
                check(button.getLayoutParams().height == -2 && button.getMinHeight() == 48 && button.getMinimumHeight() == 48,
                        "a minimum, so large text is not cut");
            }
            marked.left(7);
            check(!marked.canVote(lunch), "closing the sheet gives up what was not sent");
            int free = View.MeasureSpec.UNSPECIFIED;
            int wide = card.measureForTest(View.MeasureSpec.makeMeasureSpec(900, View.MeasureSpec.EXACTLY), free);
            int narrow = card.measureForTest(View.MeasureSpec.makeMeasureSpec(300, View.MeasureSpec.EXACTLY), free);
            check(View.MeasureSpec.getSize(wide) == PollCard.MAX_WIDTH_DP
                    && View.MeasureSpec.getMode(wide) == View.MeasureSpec.EXACTLY, "limited like a bubble in landscape");
            check(View.MeasureSpec.getSize(narrow) == 300, "a narrow screen keeps its width");
        } finally {
            Configuration.current = new Configuration();
        }
    }

    private static PollFlow quiet() {
        return new PollFlow(null, null, new PollFlow.Screen() {
            public void confirm(PollFlow.Command command, Runnable yes, Runnable no) {}
            public void status(String text) {}
            public void changed() {}
        });
    }

    private static void aLongPollIsFolded() {
        List<String> row = new ArrayList<>(Arrays.asList("8", "Which day?"));
        for (int day = 1; day <= 12; day++) {
            row.addAll(Arrays.asList(String.valueOf(day), "Day " + day, day == 9 ? "1" : "0", day == 11 ? "2" : day == 9 ? "1" : "0", "0"));
        }
        Polls.Poll poll = Polls.parse(row.toArray(new String[0]));
        StringBuilder shown = new StringBuilder();
        for (Polls.Choice choice : Polls.leading(poll)) shown.append(choice.id).append(' ');
        check("1 9 11 ".contentEquals(shown), "yours and the leading ones, in the poll's order: " + shown);
        Polls.Poll two = Polls.parse(new String[] {"9", "Lunch?", "1", "Soup", "1", "2", "2", "You", "Ada", "900", "8",
                "2", "Rice", "0", "1", "1", "Ada", "8", "3", "Bread", "0", "1", "1", "Bo", "9"});
        check(two.people() == 3 && Polls.share(2, 3) == 666 && Polls.share(0, 0) == 0, "someone who chose two counts once");
        PollFlow flow = quiet();
        PollCard card = new PollCard(new Context(), Palette.LIGHT, GROUP, poll, flow, null, 0xff0060df, () -> {});
        check(card.getChildCount() == 2 + 3 + 2 && "9 more options".contentEquals(((TextView) card.getChildAt(5)).getText())
                && "Change vote".contentEquals(((TextView) card.getChildAt(6)).getText()), "short in the chat");
        PollSheet sheet = new PollSheet(new Context(), Palette.LIGHT, GROUP, poll, flow, null, 0xff0060df, () -> {}, (field, on) -> {});
        check(sheet.options.getChildCount() == 12, "all options in the sheet");
        check(flow.before(500, 200) == 200 && flow.before(500, 700) == 200, "a bar grows from where it was");
    }

    private static void bumpsSayWhoBumpedWhose() {
        // A chat of two is called by the other's name, so nothing in it needs that name again.
        Chat two = new Chat(said("1", "ada", "Ada", 0, "one"));
        check(identity(two.row(0)).getVisibility() == View.VISIBLE, "a group names who writes");
        two.adapter.chatName = "Ada";
        check(identity(two.row(0)).getVisibility() == View.GONE
                && "Ada. one".contentEquals(body(two.row(0)).getContentDescription()), "TalkBack still says who");
        String[][] cases = {
            {"ada", OWNER, null, "Ada bumped your message"},
            {"ada", "ada", "Ada", "Ada bumped their message"},
            {"ada", "bo", "Bo", "Ada bumped Bo's message"},
            {"ada", "gone", null, "Ada bumped a message"},
            {OWNER, OWNER, null, "You bumped your message"},
            {OWNER, "bo", "Bo", "You bumped Bo's message"},
        };
        for (String[] one : cases) {
            boolean own = OWNER.equals(one[0]);
            Chat chat = new Chat(new NativeInbox.Message("r", GROUP, one[0], "", MINUTE, null, null, null, false, -1,
                    own ? null : "Ada", false, NativeInbox.KIND_BUMPED, false, false, null, to(one[1], one[2], "first"),
                    false, null));
            LinearLayout row = chat.row(0);
            check(one[3].contentEquals(identity(row).getText()), one[3]);
            check("first".contentEquals(body(row).getText()) && quote(row).getVisibility() == View.GONE,
                    "a bump is what it brings up, not a quote of it");
            check(body(row).performClick() && chat.opened.size() == 1 && identity(row).performClick()
                    && chat.opened.size() == 2, "and leads to it where it is not among the rows");
            check(body(row).performLongClick() && chat.held.size() == 1 && "r".equals(chat.held.get(0).id),
                    "a long press is about the bump");
        }
        // The original is here: the whole of it is shown, though the excerpt is cut.
        NativeInbox.Message bump = new NativeInbox.Message("r", GROUP, OWNER, "", 2 * MINUTE, null, null, null, false, -1,
                null, false, NativeInbox.KIND_BUMPED, false, false, null, to("bo", "Bo", "the wh…"), false, null);
        Chat near = new Chat(said("target", "bo", "Bo", MINUTE, "the whole of it"), bump);
        LinearLayout again = near.row(1);
        check("the whole of it".contentEquals(body(again).getText()), "the original itself, once more");
        check(body(again).performLongClick() && "r".equals(near.held.get(0).id), "still held as the bump");
        Chat gone = new Chat(message("target", "bo", "Bo", MINUTE, "", true, null, null, null), bump);
        check("the wh…".contentEquals(body(gone.row(1)).getText()), "an unsent original is not drawn as ours");
        check(NativeInbox.Message.unshown(NativeInbox.KIND_BUMPED) && !NativeInbox.Message.unshown(NativeInbox.KIND_GIF)
                && "You bumped a message.".equals(NativeInbox.Message.sentLine(NativeInbox.KIND_BUMPED, "You"))
                && "Ada bumped a message.".equals(NativeInbox.Message.sentLine(NativeInbox.KIND_BUMPED, "Ada"))
                && "Bumped a message.".equals(NativeInbox.Message.sentLine(NativeInbox.KIND_BUMPED, null))
                && "You sent a location.".equals(NativeInbox.Message.sentLine(NativeInbox.KIND_LOCATION, "You"))
                && "Ada sent a live location.".equals(NativeInbox.Message.sentLine(NativeInbox.KIND_LIVE_LOCATION, "Ada"))
                && "Bumped a message.".equals(NativeInbox.Message.noticeText(NativeInbox.KIND_BUMPED, "Bumped a message.")),
                "the words for a bump");
    }

    /** A row with no text of its own says what the chat list would, above its caption. */
    private static void aFileOnItsWayIsNamed() {
        Object[][] files = {
            { "image/jpeg", false, false, "", "You sent a photo." },
            { "video/mp4", false, false, "look", "You sent a video.\nlook" },
            { "audio/mp4", false, true, "", "You sent a voice message." },
            { "audio/mpeg", false, false, "", "\uD83C\uDFB5 Audio" },
            { "application/pdf", false, false, "", "You sent a file." },
            { "image/webp", true, false, "", "You sent a sticker." },
        };
        for (Object[] file : files) {
            Chat chat = new Chat(ours("a", 1, true, false));
            NativeSendFlow flow = accepting(new HashMap<>());
            if (!flow.submitFile("thread", new NativeSendFlow.File("name", (String) file[0], new byte[]{1},
                    (Boolean) file[1], false, (Boolean) file[2], 0, 0, new byte[0]).withCaption((String) file[3]))) {
                throw new AssertionError("not sent");
            }
            chat.adapter.waiting(flow.waiting(id -> false));
            TextView body = (TextView) chat.row(1).getChildAt(4);
            check(((String) file[4]).contentEquals(body.getText())
                    && ("You. " + file[4] + ". Sending").contentEquals(body.getContentDescription()),
                    "names " + file[0]);
        }
    }

    /** A checked plain chat whose sends are all taken and end as {@code outcomes} says. */
    static NativeSendFlow accepting(Map<Long, NativeSendFlow.Outcome> outcomes) {
        NativeSendFlow flow = new NativeSendFlow(new NativeSendFlow.Sender() {
            private long next = 1;
            @Override public boolean allowed() { return true; }
            @Override public void checkThread(String thread, java.util.function.Consumer<NativeSendFlow.Kind> done) {
                done.accept(NativeSendFlow.Kind.PLAIN);
            }
            @Override public long send(String thread, NativeSendFlow.Kind kind, String text) { return next++; }
            @Override public long sendFile(String thread, NativeSendFlow.Kind kind, NativeSendFlow.File file) {
                return next++;
            }
            @Override public long large(String thread, NativeSendFlow.Kind kind, String emoji, int size) { return next++; }
            @Override public NativeSendFlow.Outcome outcome(long request) { return outcomes.get(request); }
            @Override public boolean live() { return true; }
        }, null);
        flow.open("thread");
        return flow;
    }

    /** The rows a flow holds for texts pressed one after another, the earlier ones confirmed. */
    private static List<NativeSendFlow.Waiting> onTheirWay(String... words) {
        final Map<Long, NativeSendFlow.Outcome> outcomes = new HashMap<>();
        NativeSendFlow flow = accepting(outcomes);
        for (int i = 0; i < words.length; i++) {
            if (!flow.submit(words[i])) throw new AssertionError("not sent");
            if (i + 1 == words.length) break;
            outcomes.put((long) i + 1, new NativeSendFlow.Outcome("confirmed", null, 0));
            flow.refresh();
        }
        return flow.waiting(id -> false);
    }

    /** One of ours in a group, and what is known of where it got. */
    private static NativeInbox.Message ours(String id, long at, boolean delivered, boolean seen, String... readers) {
        NativeInbox.Message message = new NativeInbox.Message(id, GROUP, OWNER, "mine " + id, at, null, null, null,
                false, -1, null, false, NativeInbox.KIND_TEXT, false, false, null, null, seen);
        message.delivered = delivered;
        if (readers.length > 0) message.readers = readers;
        return message;
    }

    private static StateMark mark(LinearLayout row) {
        for (int i = 0; i < row.getChildCount(); i++) {
            if (row.getChildAt(i) instanceof StateMark) return (StateMark) row.getChildAt(i);
        }
        throw new AssertionError("row without a mark");
    }

    /** -1 where the row shows none. */
    private static int marked(Chat chat, int position) {
        StateMark mark = mark(chat.row(position));
        return mark.getVisibility() == View.VISIBLE ? mark.state() : -1;
    }

    private static void marks(Chat chat, int... expected) {
        StringBuilder shown = new StringBuilder(), wanted = new StringBuilder();
        for (int i = 0; i < expected.length; i++) {
            shown.append(marked(chat, i)).append(' ');
            wanted.append(expected[i]).append(' ');
        }
        check(wanted.toString().contentEquals(shown), "marks " + shown + "for " + wanted);
    }

    private static void theMarkSaysNoMoreThanIsKnown() {
        final int no = -1, sent = StateMark.SENT, got = StateMark.DELIVERED;
        // Only the newest of a run in one state carries it.
        marks(new Chat(ours("a", 1, false, false), ours("b", 2, false, false)), no, sent);
        marks(new Chat(ours("a", 1, true, false), ours("b", 2, true, false)), no, got);
        // The other way round the newest speaks for itself, as in Messenger.
        // A newer message further along than an older one leaves the older one its own mark.
        marks(new Chat(ours("a", 1, true, false), ours("b", 2, false, false), ours("c", 3, true, false)),
                no, sent, got);
        // Nothing is known below the oldest receipt: messages from before this app kept them stay quiet.
        marks(new Chat(ours("a", 1, false, false), ours("b", 2, false, false), ours("c", 3, true, false)),
                no, no, got);
        marks(new Chat(ours("a", 1, true, false), ours("b", 2, true, false), ours("c", 3, false, false)),
                no, no, sent);
        // Read messages carry pictures, not marks; what is not read behind a read one keeps its mark.
        marks(new Chat(ours("a", 1, true, false), ours("b", 2, true, true), ours("c", 3, true, false)),
                got, no, got);
        marks(new Chat(ours("a", 1, true, true), ours("b", 2, true, true)), no, no);
        // Someone else's message and an unsent one have none, and an unsent one does not stand for the newest.
        marks(new Chat(ours("a", 1, false, false), said("b", "ada", "Ada", 2, "theirs"),
                message("c", OWNER, null, 3, "", true, null, null, null)), sent, no, no);
        // The local inbox knows of no account, so it marks nothing.
        NativeInboxAdapter local = new NativeInboxAdapter(new Context(), 1f, m -> {}, p -> {}, m -> {}, r -> {});
        local.submit(NativeInboxController.Screen.HISTORY, Arrays.asList(ours("a", 1, true, false)), null,
                Collections.<NativeInboxCompose.Pending>emptyList());
        check(mark((LinearLayout) local.getView(0, null, null)).getVisibility() == View.GONE, "no account, no mark");
    }

    private static void theMarkIsDrawnInTheChatsColorUnderTheBubble() {
        Chat chat = new Chat(ours("a", 1, false, false));
        chat.adapter.accent = 0xff112233;
        StateMark mark = mark(chat.row(0));
        check(place(mark).width == 14 && place(mark).height == 14 && place(mark).topMargin == 2
                && place(mark).getMarginEnd() == 4, "under the bubble, at its end");
        check(mark.getImportantForAccessibility() == View.IMPORTANT_FOR_ACCESSIBILITY_NO
                && mark.getContentDescription() == null && !mark.isClickable(), "the picture says nothing by itself");
        mark.layout(0, 0, 14, 14);
        check("circle ff112233 6.25;line ff112233;line ff112233;".equals(drawn(mark)), "sent: a ring with a check, "
                + drawn(mark));
        mark.show(StateMark.DELIVERED, 0xff112233, 0xff445566);
        check("circle ff112233 7.0;line ff445566;line ff445566;".equals(drawn(mark)), "delivered: filled, "
                + drawn(mark));
        mark.show(StateMark.SENDING, 0xff112233, 0xff445566);
        check("circle ff112233 6.25;".equals(drawn(mark)), "sending: an empty ring, " + drawn(mark));
    }

    private static String drawn(View view) {
        android.graphics.Canvas canvas = new android.graphics.Canvas();
        view.draw(canvas);
        return canvas.drawn.toString();
    }

    private static void aTapAndTalkBackSayHowFarAMessageGot() {
        Chat chat = new Chat(ours("a", 1, false, false), ours("b", 2, true, false), ours("c", 3, true, true));
        String[] words = {"Sent", "Delivered", "Seen"};
        for (int i = 0; i < 3; i++) {
            LinearLayout row = chat.row(i);
            TextView line = last(row, 1);
            check(line.getVisibility() == View.GONE, "not written out before a tap, row " + i);
            check(("You. mine " + "abc".charAt(i) + ". " + words[i]).contentEquals(body(row).getContentDescription()),
                    "TalkBack hears " + body(row).getContentDescription());
            body(row).performClick();
            chat.row(i, row);
            check(line.getVisibility() == View.VISIBLE && words[i].contentEquals(line.getText())
                    && row.getChildAt(0).getVisibility() == View.VISIBLE, "a tap shows the time and " + words[i]);
        }
        NativeInbox.Message group = new NativeInbox.Message("g", GROUP, OWNER, "mine", 4, null, null, null, false, -1,
                null, false, NativeInbox.KIND_TEXT, false, false, null, null, true, null, "Seen by Ada, 1 more");
        Chat named = new Chat(group);
        LinearLayout row = named.row(0);
        check(last(row, 1).getVisibility() == View.GONE
                && "You. mine. Seen by Ada, 1 more".contentEquals(body(row).getContentDescription()),
                "the names moved into what a tap shows and TalkBack reads");
        body(row).performClick();
        named.row(0, row);
        check("Seen by Ada, 1 more".contentEquals(last(row, 1).getText()), "a tap names the readers");
        LinearLayout theirs = new Chat(said("1", "ada", "Ada", 0, "one")).row(0);
        check(!String.valueOf(body(theirs).getContentDescription()).contains("Sent"), "nothing is claimed of theirs");
    }

    private static LinearLayout readers(LinearLayout row) {
        View before = row.getChildAt(row.getChildCount() - 2);
        return before instanceof LinearLayout ? (LinearLayout) before : null;
    }

    private static List<TextView> faces(LinearLayout row) {
        List<TextView> shown = new ArrayList<>();
        LinearLayout strip = readers(row);
        if (strip == null || strip.getVisibility() != View.VISIBLE) return shown;
        for (int i = 0; i < strip.getChildCount() - 1; i++) {
            if (strip.getChildAt(i).getVisibility() == View.VISIBLE) shown.add((TextView) strip.getChildAt(i));
        }
        return shown;
    }

    private static TextView more(LinearLayout row) {
        LinearLayout strip = readers(row);
        return (TextView) strip.getChildAt(strip.getChildCount() - 1);
    }

    private static void readersArePicturesUnderTheMessage() {
        NativeInbox.Message many = ours("a", 1, true, true, "ada", "Ada", "bo", "Bo", "100", "");
        many.moreReaders = 2;
        Chat chat = new Chat(many, ours("b", 2, true, true, "bo", "Bo"), ours("c", 3, true, false));
        Drawable ada = new Drawable();
        chat.look.pictures.put("c:ada", ada);
        LinearLayout row = chat.row(0);
        List<TextView> faces = faces(row);
        check(faces.size() == 3 && faces.get(0).getBackground() == ada && "B".contentEquals(faces.get(1).getText()),
                "a picture where one is saved, an initial elsewhere");
        check("F".contentEquals(faces.get(2).getText()), "a nameless account number is not shown");
        check("c:bo".equals(chat.look.waiting.get(faces.get(1))), "asked by the reader's ID");
        check(more(row).getVisibility() == View.VISIBLE && "+2".contentEquals(more(row).getText()), "then a count");
        for (TextView face : faces) {
            check(place(face).width == 14 && place(face).height == 14 && face.getContentDescription() == null
                    && face.getImportantForAccessibility() == View.IMPORTANT_FOR_ACCESSIBILITY_NO, "small and silent");
        }
        check(place(readers(row)).getMarginEnd() == 4, "in the mark's place");

        // A recycled row lets go of the pictures it no longer shows.
        chat.row(1, row);
        check(faces(row).size() == 1 && more(row).getVisibility() == View.GONE
                && chat.look.waiting.containsKey(faces.get(0)) && !chat.look.waiting.containsKey(faces.get(1))
                && !chat.look.waiting.containsKey(faces.get(2)), "one reader left");
        chat.row(2, row);
        check(faces(row).isEmpty() && readers(row).getVisibility() == View.GONE
                && !chat.look.waiting.containsKey(faces.get(0)), "an unread message waits for no picture");
        check(readers(chat.row(2)) == null, "a row that never had a reader builds nothing for one");

        // The other person of a one-to-one is the header's picture.
        NativeInbox.Message direct = new NativeInbox.Message("d", "mai", OWNER, "hi", 0, null, null, null, false, -1,
                null, false, NativeInbox.KIND_TEXT, false, false, null, null, true);
        direct.readers = new String[] {"mai", "Mai"};
        Chat plain = new Chat(direct);
        check("mai".equals(plain.look.waiting.get(faces(plain.row(0)).get(0))), "one-to-one uses the chat's picture");

        // Under what someone else wrote too, at the end of the row.
        NativeInbox.Message theirs = new NativeInbox.Message("e", GROUP, "ada", "hi", 0, null, null, null, false, -1,
                null, false, NativeInbox.KIND_TEXT, false, false, null, null, false);
        theirs.readers = new String[] {"ada", "Ada", "bo", "Bo"};
        LinearLayout answer = new Chat(theirs).row(0);
        check(faces(answer).size() == 2 && place(readers(answer)).gravity == android.view.Gravity.END, "readers of another's message");
        check(answer.getPaddingEnd() + place(readers(answer)).getMarginEnd() == row.getPaddingEnd() + 4, "in line with those under ours");
    }

    private static void aMessageOnItsWayHasAnEmptyRing() {
        Chat chat = new Chat(ours("a", 1, true, false));
        check(chat.adapter.getCount() == 1 && chat.adapter.getViewTypeCount() == 8, "nothing on its way");
        chat.adapter.waiting(onTheirWay("on its way"));
        check(chat.adapter.getCount() == 2 && chat.adapter.getItemViewType(1) == 4 && chat.adapter.key(1) == null
                && chat.adapter.time(1) == 0, "a last row that names no saved message");
        check(chat.adapter.capture(1, 0).receivedIndex == 0 && chat.adapter.capture(1, 0).clientId == null,
                "coming back lands on the newest saved row");
        LinearLayout row = chat.row(1);
        TextView body = (TextView) row.getChildAt(4);
        check("on its way".contentEquals(body.getText())
                && "You. on its way. Sending".contentEquals(body.getContentDescription())
                && mark(row).state() == StateMark.SENDING && row.getPaddingEnd() == 8, "an empty ring under it");
        check(marked(chat, 0) == -1, "the only mark is the newest one's");
        // A new page of rows keeps it last, and it goes when the send ends.
        chat.adapter.submit(NativeInboxController.Screen.HISTORY,
                Arrays.asList(ours("b", 2, false, false), ours("a", 1, true, false)), null,
                Collections.<NativeInboxCompose.Pending>emptyList());
        check(chat.adapter.getCount() == 3 && chat.adapter.getItemViewType(2) == 4, "still last");
        chat.adapter.waiting(Collections.<NativeSendFlow.Waiting>emptyList());
        check(chat.adapter.getCount() == 2, "gone with the send");
        chat.adapter.waiting(onTheirWay("x"));
        chat.adapter.submit(NativeInboxController.Screen.THREADS, Arrays.asList(ours("a", 1, true, false)), null,
                Collections.<NativeInboxCompose.Pending>emptyList());
        check(chat.adapter.getCount() == 1, "the chat list has no such row");
    }

    /** A held quick reaction is drawn by the held look's scale; every other message keeps its usual size. */
    /** A photo stands in the chat as itself from the press on, with a ring that takes it back. */
    private static void aPhotoOnItsWayShowsItself() {
        Chat chat = new Chat(ours("a", 1, true, false));
        NativeSendFlow flow = accepting(new HashMap<>());
        String thread = "thread";
        int[] stopped = {0};
        NativeSendFlow.Trip trip = new NativeSendFlow.Trip() {
            @Override public float done() { return .5f; }
            @Override public boolean stoppable() { return true; }
            @Override public void stop() { stopped[0]++; }
            @Override public void again(NativeSendFlow.Waiting row) {}
            @Override public void over() {}
        };
        flow.make(thread, NativeSendFlow.Thing.PHOTO, "caption", null, new android.graphics.drawable.GradientDrawable(), trip);
        chat.adapter.waiting(flow.waiting(id -> false));
        LinearLayout row = chat.row(1);
        android.widget.FrameLayout frame = (android.widget.FrameLayout) row.getChildAt(3);
        check(frame.getVisibility() == View.VISIBLE && "caption".contentEquals(((TextView) row.getChildAt(4)).getText()),
                "the picture, and the caption under it");
        check(frame.getChildAt(1).performClick() && stopped[0] == 1, "its ring takes it back");
        flow.make(thread, NativeSendFlow.Thing.FILE, "", null, null, trip);
        chat.adapter.waiting(flow.waiting(id -> false));
        row = chat.row(2);
        check(row.getChildAt(3).getVisibility() == View.GONE && row.getChildAt(4).getVisibility() == View.VISIBLE,
                "a file without a picture says what it is");
    }

    private static void aHeldEmojiIsDrawnLargerThanAnOrdinaryOne() {
        final String thumbs = new String(Character.toChars(0x1F44D));
        NativeInbox.Message plain = said("p", "ada", "Ada", 0, thumbs);
        NativeInbox.Message words = said("w", "ada", "Ada", MINUTE, "hello");
        NativeInbox.Message[] held = new NativeInbox.Message[4];
        for (int size = 1; size <= 3; size++) {
            held[size] = said("h" + size, "ada", "Ada", (size + 1) * MINUTE, thumbs);
            held[size].hotEmoji = size;
        }
        NativeInbox.Message wordy = said("x", "ada", "Ada", 5 * MINUTE, "hello");
        wordy.hotEmoji = 3;
        NativeInbox.Message unsent = message("u", "ada", "Ada", 6 * MINUTE, thumbs, true, null, null, null);
        unsent.hotEmoji = 3;
        NativeInbox.Message copied = said("c", "ada", "Ada", 7 * MINUTE, thumbs);
        copied.hotEmoji = 2;
        copied = copied.with(null, null);
        check(copied.hotEmoji == 2, "a copy for local state keeps the size");
        Chat chat = new Chat(plain, words, held[1], held[2], held[3], wordy, unsent, copied);
        float usual = 16 * EmojiText.BIG_SCALE;
        check(body(chat.row(0)).getTextSize() == usual, "an ordinary emoji is the usual big size");
        check(body(chat.row(1)).getTextSize() == 16, "words stay small");
        float last = usual;
        for (int size = 1; size <= 3; size++) {
            float shown = body(chat.row(size + 1)).getTextSize();
            check(shown == usual * HoldToSize.scale(size) && shown > last, "size " + size + " follows the held look: " + shown);
            last = shown;
        }
        check(body(chat.row(5)).getTextSize() == 16, "a size on words changes nothing");
        check(body(chat.row(6)).getTextSize() == 16, "an unsent message is no emoji");
        check(body(chat.row(7)).getTextSize() == usual * HoldToSize.scale(2), "the copy is drawn as the original");
        // TalkBack says what it said before.
        TextView said = body(chat.row(4));
        check(said.getContentDescription() == null || said.getContentDescription().toString().endsWith(thumbs),
                "the spoken text is the emoji itself");
        // A recycled row does not keep a size for the next message.
        LinearLayout row = chat.row(4);
        chat.row(0, row);
        check(body(row).getTextSize() == usual, "a recycled row starts from the usual size");
        for (int bad : new int[] {-1, 0, 4, 99}) check(EmojiText.bigScale(bad) == EmojiText.BIG_SCALE, "no size for " + bad);
    }

    /** A held quick reaction on its way is drawn at the size its saved message has, before and after the echo. */
    private static void aHeldEmojiOnItsWayKeepsItsSizeWhenSaved() {
        final String thumbs = new String(Character.toChars(0x1F44D));
        float usual = 16 * EmojiText.BIG_SCALE, last = usual;
        for (int size = 0; size <= HoldToSize.LARGEST; size++) {
            Map<Long, NativeSendFlow.Outcome> outcomes = new HashMap<>();
            NativeSendFlow flow = accepting(outcomes);
            check(size == 0 ? flow.submit(thumbs) : flow.submitLarge("thread", thumbs, size), "sent at size " + size);
            Chat chat = new Chat(ours("a", 1, true, false));
            chat.adapter.waiting(flow.waiting(id -> false));
            float waiting = ((TextView) chat.row(1).getChildAt(4)).getTextSize();
            check(waiting == usual * (size == 0 ? 1 : HoldToSize.scale(size)) && (size == 0 || waiting > last),
                    "on its way at size " + size + ": " + waiting);
            last = waiting;
            // Confirmed, still waiting for its saved row: the same size.
            outcomes.put(1L, new NativeSendFlow.Outcome("confirmed", null, 0));
            flow.refresh();
            chat.adapter.waiting(flow.waiting(id -> false));
            check(((TextView) chat.row(1).getChildAt(4)).getTextSize() == waiting, "confirmed keeps size " + size);
            // The echo: the saved message, with the size the reader returns, takes its place.
            NativeInbox.Message echo = new NativeInbox.Message("b", GROUP, OWNER, thumbs, 2, null, null, null,
                    false, -1, null, false, NativeInbox.KIND_TEXT, false, false, null, null, false);
            echo.hotEmoji = size;
            chat.adapter.submit(NativeInboxController.Screen.HISTORY, Arrays.asList(echo, ours("a", 1, true, false)), null,
                    Collections.<NativeInboxCompose.Pending>emptyList());
            chat.adapter.waiting(Collections.<NativeSendFlow.Waiting>emptyList());
            check(chat.adapter.getCount() == 2, "the row on its way is gone");
            check(body(chat.row(1)).getTextSize() == waiting, "the saved message is the size of size " + size + ": "
                    + body(chat.row(1)).getTextSize() + " after " + waiting);
        }
        // Words are never drawn large, whatever a row says.
        NativeSendFlow flow = accepting(new HashMap<Long, NativeSendFlow.Outcome>());
        check(flow.submitLarge("thread", "hello", 3), "words sent as held");
        Chat chat = new Chat(ours("a", 1, true, false));
        chat.adapter.waiting(flow.waiting(id -> false));
        check(((TextView) chat.row(1).getChildAt(4)).getTextSize() == 16, "words stay small");
    }

    public static void main(String[] args) {
        theMarkSaysNoMoreThanIsKnown();
        theMarkIsDrawnInTheChatsColorUnderTheBubble();
        aTapAndTalkBackSayHowFarAMessageGot();
        readersArePicturesUnderTheMessage();
        aMessageOnItsWayHasAnEmptyRing();
        aPhotoOnItsWayShowsItself();
        aFileOnItsWayIsNamed();
        senderPicturesEndEachRun();
        recycledRowsNeverShowAnotherPerson();
        quotedRepliesSayWhoAnsweredWhom();
        bumpsSayWhoBumpedWhose();
        reactionsAreOnePill();
        unsentMessagesAreOutlines();
        darkModeUsesDarkColors();
        rightToLeftMovesTheWholeReply();
        onlyTheMessageIsDraggedToAnswerIt();
        pollCardFitsLargeTextAndWideScreens();
        aLongPollIsFolded();
        aHeldEmojiIsDrawnLargerThanAnOrdinaryOne();
        aHeldEmojiOnItsWayKeepsItsSizeWhenSaved();
        System.out.println("ConversationLookTest: " + assertions + " assertions passed");
    }
}
