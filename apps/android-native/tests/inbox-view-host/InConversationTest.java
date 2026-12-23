package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.view.View;
import android.view.ViewGroup;
import android.widget.LinearLayout;
import android.widget.SeekBar;
import android.widget.TextView;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** What happens in the conversation itself: voice messages in their bubbles, and who is typing. */
public final class InConversationTest {
    private static final String THREAD = NativeInboxViewTest.SECOND.threadId;
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    public static void main(String[] args) {
        aVoiceMessageHasABubbleAndReadsNothing();
        aPressLoadsAndPlays();
        aRecycledRowDoesNotKeepTheSound();
        oneAtATime();
        unsentAndRemovedMessagesStop();
        leavingTheChatStops();
        theBarCanBeDragged();
        otherRowsKeepTheirLabel();
        typingIsABubbleAtTheEnd();
        typingDoesNotMoveAReaderFurtherUp();
        theDotsRunOnlyWhileDrawn();
        theListSaysWhenPicturesMayMove();
        aRestoredReplyNamesItsAuthor();
        System.out.println("PASS " + assertions + " in conversation assertions.");
    }

    private static NativeInbox.Message said(String id, String sender, String name, long at, int kind, String body,
            boolean unsent) {
        return new NativeInbox.Message(id, THREAD, sender, body, at, null, null, null, false, -1, name, false,
                kind, false, unsent, null);
    }

    /** A draft from an earlier run has only the ID of the message it answers. */
    private static void aRestoredReplyNamesItsAuthor() {
        java.util.List<NativeInbox.Message> rows = java.util.Arrays.asList(
                said("mine", "local-owner", null, 9_000, NativeInbox.KIND_TEXT, "mine", false), text("theirs", 8_000));
        try (PhotoGridTest.Chat chat = new PhotoGridTest.Chat(PhotoGridTest.page(null, rows))) {
            check("Robin".equals(chat.h.view.repliedTo(new NativeInboxCompose.Reply("theirs", "", "words"))),
                    "their message, by its ID");
            check("yourself".equals(chat.h.view.repliedTo(new NativeInboxCompose.Reply("mine", "", "mine"))),
                    "one's own, by its ID");
            check(chat.h.view.repliedTo(new NativeInboxCompose.Reply("gone", "", "words")) == null,
                    "nobody is guessed for a message that is not here");
            check("Robin".equals(chat.h.view.repliedTo(new NativeInboxCompose.Reply("gone", "peer", "words"))),
                    "a known sender is still found by their other messages");
        }
    }

    private static NativeInbox.Message voice(String id, long at) {
        return said(id, "peer", "Robin", at, NativeInbox.KIND_VOICE, "", false);
    }

    private static NativeInbox.Message text(String id, long at) {
        return said(id, "peer", "Robin", at, NativeInbox.KIND_TEXT, "words " + id, false);
    }

    /** A player that only says what it was told. */
    private static final class Sound implements VoicePlayer.Engine {
        byte[] bytes;
        Runnable ready, ended, failed;
        boolean playing, released;
        int position;
        float speed;
        @Override public void load(MediaData read, Runnable onReady, Runnable onEnded, Runnable onFailed) {
            bytes = read.bytes();
            ready = onReady;
            ended = onEnded;
            failed = onFailed;
        }
        @Override public int duration() { return 8000; }
        @Override public int position() { return position; }
        @Override public boolean start(float wanted) { playing = true; speed = wanted; return true; }
        @Override public void pause() { playing = false; }
        @Override public void seek(int millis) { position = millis; }
        @Override public void speed(float wanted) { speed = wanted; }
        @Override public void release() { playing = false; released = true; }
    }

    /** The files, the sound output and the worker, all driven by the test. */
    private static final class Phone implements VoiceRows.Files, VoicePlayer.Host {
        final ArrayDeque<Runnable> worker = new ArrayDeque<>(), main = new ArrayDeque<>();
        final List<Sound> sounds = new ArrayList<>();
        final List<String> loaded = new ArrayList<>(), shaped = new ArrayList<>(), held = new ArrayList<>(),
                left = new ArrayList<>();
        final List<String> gone = new ArrayList<>();
        final VoiceRows rows = new VoiceRows(this, this, worker::add, main::add, () -> {});
        long session = 4;
        Runnable tick;

        @Override public long session() { return session; }
        @Override public Long token(long s, NativeInbox.Message row) { return gone.contains(row.id) ? null : 7L; }
        @Override public MediaData load(long s, NativeInbox.Message row, long token, MediaTransfer transfer) {
            loaded.add(row.id);
            return MediaData.of(new byte[] {1, 2, 3});
        }
        @Override public byte[] shape(long s, NativeInbox.Message row) {
            shaped.add(row.id);
            return new byte[] {0, 0, 0, 8, 10, 90};
        }
        @Override public VoicePlayer.Engine engine() {
            Sound sound = new Sound();
            sounds.add(sound);
            return sound;
        }
        @Override public boolean takeSound(Runnable lost) { return true; }
        @Override public void giveSound() {}
        @Override public void later(Runnable task, long delay) { tick = task; }
        @Override public void cancel(Runnable task) { if (tick == task) tick = null; }

        Sound sound() { return sounds.get(sounds.size() - 1); }

        void run() {
            while (!worker.isEmpty() || !main.isEmpty()) {
                if (!worker.isEmpty()) worker.remove().run();
                else main.remove().run();
            }
        }

        /** The press is answered and the player is ready. */
        void start() {
            run();
            sound().ready.run();
        }
    }

    /** A signed-in chat whose voice rows are served by a {@link Phone}. */
    private static final class Chat implements AutoCloseable {
        final Phone phone = new Phone();
        final NativeInboxViewTest.ScriptedSender session = new NativeInboxViewTest.ScriptedSender();
        final List<String> did = new ArrayList<>();
        final NativeInboxViewTest.Inbox h;
        String[] typing;
        int mediaParts, placed, rested;

        Chat(boolean plays, NativeInbox.Message... newestFirst) {
            NativeInboxViewTest.senderForNext = session;
            NativeInboxViewTest.featuresForNext = new NativeInboxView.Features() {
                public void avatar(TextView view, String thread) {}
                public void openMedia(NativeInbox.Message row) { did.add("open " + row.id); }
                public void pick(String thread, NativeSendBar bar) {}
                public int accent(String thread) { return Palette.LIGHT.outgoing; }
                public void details(String thread, Runnable refresh, Runnable search) {}
                public void dispose() { phone.rows.close(); }
                public long mediaStamp(NativeInbox.Message row) { return mediaParts; }
                public boolean playsVoice() { return plays; }
                public void voiceBubble(VoiceBubble view, NativeInbox.Message row, String said, String told) {
                    phone.rows.bind(view, row, said, told);
                }
                public void leftChat() {
                    phone.rows.stop();
                    did.add("left");
                }
                public void placed() { placed++; }
                public void rest() { rested++; }
                public void historyChanged() { phone.rows.changed(); }
                public String[] typing(String thread) { return typing; }
                public boolean supportsRemoval() { return true; }
                public void removalKind(String thread, java.util.function.IntConsumer ready) { ready.accept(1); }
            };
            try {
                h = new NativeInboxViewTest.Inbox();
                h.complete(null, null, NativeInboxViewTest.page(null, NativeInboxViewTest.SECOND));
                h.row(0, null).performClick();
                h.drain();
                h.complete(THREAD, null, new NativeInbox.Page(newestFirst, null, null, 0));
            } finally {
                NativeInboxViewTest.senderForNext = null;
                NativeInboxViewTest.featuresForNext = null;
            }
            session.checks.remove(0).accept(NativeSendFlow.Kind.PLAIN);
            settle();
        }

        Chat(NativeInbox.Message... newestFirst) { this(true, newestFirst); }

        void settle() {
            h.drain();
            h.rows.runPosted();
            h.drain();
        }

        /** Another read of the chat, as after a sync. */
        void read(NativeInbox.Message... newestFirst) {
            NativeInbox.Changes.publish("/fixture/inbox.sqlite", "local-owner");
            h.drain();
            h.complete(THREAD, null, new NativeInbox.Page(newestFirst, null, null, 0));
            settle();
        }

        LinearLayout row(String id, View recycled) {
            int at = h.adapter.find(id);
            check(at >= 0, id + " is in the list");
            return (LinearLayout) h.adapter.getView(at, recycled, h.rows);
        }

        LinearLayout row(String id) { return row(id, null); }

        @Override public void close() { h.close(); }
    }

    /** Moving pictures start from the list's placing and stop when it is covered or left. */
    private static void theListSaysWhenPicturesMayMove() {
        try (Chat chat = new Chat(text("t1", 1000))) {
            check(chat.placed > 0 && chat.rested == 0, "a shown chat is placed");
            int placed = chat.placed;
            chat.h.rows.onWindowFocusChanged(false);
            chat.settle();
            check(chat.rested == 1 && chat.placed == placed, "a covered one rests and is not placed");
            chat.h.rows.onWindowFocusChanged(true);
            chat.settle();
            check(chat.placed > placed, "and is placed again");
            chat.did.clear();
            chat.h.back.performClick();
            chat.settle();
            check(chat.did.contains("left"), "leaving the chat is told");
        }
    }

    private static <T> T child(View root, Class<T> type) {
        if (type.isInstance(root)) return type.cast(root);
        if (root instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) root;
            for (int i = 0; i < group.getChildCount(); i++) {
                T found = child(group.getChildAt(i), type);
                if (found != null) return found;
            }
        }
        return null;
    }

    /** The bubble of a row, or null when it shows none. */
    private static VoiceBubble bubble(LinearLayout row) {
        VoiceBubble bubble = child(row, VoiceBubble.class);
        return bubble == null || bubble.getVisibility() == View.GONE ? null : bubble;
    }

    private static boolean says(View root, String words) {
        if (root.getVisibility() != View.VISIBLE) return false;
        if (root instanceof TextView && ((TextView) root).getText().toString().contains(words)) return true;
        if (root instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) root;
            for (int i = 0; i < group.getChildCount(); i++) if (says(group.getChildAt(i), words)) return true;
        }
        return false;
    }

    private static String described(View view) { return String.valueOf(view.getContentDescription()); }

    private static void aVoiceMessageHasABubbleAndReadsNothing() {
        try (Chat chat = new Chat(voice("v1", 1000), text("t1", 500))) {
            LinearLayout row = chat.row("v1");
            VoiceBubble bubble = bubble(row);
            check(bubble != null, "a voice message has a bubble");
            check(!says(row, "Tap to open") && !says(row, "Voice message"), "in place of the label");
            chat.phone.run();
            check(chat.phone.loaded.isEmpty() && chat.phone.sounds.isEmpty() && chat.phone.tick == null,
                    "nothing is downloaded, made or timed before a press");
            check(chat.phone.shaped.contains("v1"), "the saved length and bars are read");
            check("0:08".contentEquals(bubble.time.getText()), "and the length shown " + bubble.time.getText());
            check(described(bubble).equals("Robin. Voice message, 0:08"), described(bubble));
            check("Play voice message".equals(described(bubble.play)), described(bubble.play));
            check("android.widget.Button".contentEquals(bubble.play.getAccessibilityClassName()), "a button");
            check(bubble.speed.getVisibility() == View.INVISIBLE, "the speed waits, and keeps its room");
            check(!bubble.bar.isEnabled(), "an idle bar is not dragged");
            chat.row("v1");
            chat.phone.run();
            check(chat.phone.shaped.size() == 1, "read once");
            check(bubble(chat.row("t1")) == null, "text has none");
            bubble.performClick();
            check(chat.did.isEmpty(), "a tap on the bubble opens nothing");
        }
    }

    private static void aPressLoadsAndPlays() {
        try (Chat chat = new Chat(voice("v1", 1000))) {
            VoiceBubble bubble = bubble(chat.row("v1"));
            check(bubble.play.performClick(), "play");
            check("Loading…".contentEquals(bubble.time.getText()), "loading " + bubble.time.getText());
            chat.phone.start();
            check(chat.phone.loaded.equals(Arrays.asList("v1")) && chat.phone.sound().playing, "read once and played");
            check("Pause voice message".equals(described(bubble.play)), described(bubble.play));
            check(bubble.speed.getVisibility() == View.VISIBLE && "1×".contentEquals(bubble.speed.getText()), "speed");
            CharSequence shown = bubble.speed.getText();
            chat.phone.sound().position = 4000;
            chat.phone.tick.run();
            check(bubble.speed.getText() == shown, "a step does not set the speed again, which would lay the list out");
            check("0:04".contentEquals(bubble.time.getText()) && bubble.bar.getProgress() == 500, "it moves");
            check(described(bubble).contains("0:08"), "TalkBack is not told every step");
            bubble.speed.performClick();
            check(chat.phone.sound().speed == 1.5f && "Playback speed 1.5".equals(described(bubble.speed)), "faster");
            bubble.speed.performClick();
            bubble.speed.performClick();
            check(chat.phone.sound().speed == 1f, "and back");
            bubble.play.performClick();
            check(!chat.phone.sound().playing && chat.phone.tick == null, "paused, and nothing runs");
        }
    }

    private static void aRecycledRowDoesNotKeepTheSound() {
        try (Chat chat = new Chat(voice("v1", 2000), text("t1", 1000))) {
            LinearLayout row = chat.row("v1");
            VoiceBubble bubble = bubble(row);
            bubble.play.performClick();
            chat.phone.start();
            LinearLayout reused = chat.row("t1", row);
            check(reused == row && bubble(reused) == null, "the row shows the text now");
            check(chat.phone.sound().playing && chat.phone.tick == null, "it plays on, and moves no row");
            VoiceBubble again = bubble(chat.row("v1"));
            check("Pause voice message".equals(described(again.play)) && chat.phone.tick != null,
                    "scrolled back, the bubble shows it");
        }
    }

    private static void oneAtATime() {
        try (Chat chat = new Chat(voice("v2", 2000), voice("v1", 1000))) {
            VoiceBubble first = bubble(chat.row("v1")), second = bubble(chat.row("v2"));
            first.play.performClick();
            chat.phone.start();
            Sound one = chat.phone.sound();
            second.play.performClick();
            check(one.released && Arrays.equals(one.bytes, new byte[3]), "the first is let go and wiped");
            check("Play voice message".equals(described(first.play)), "its row rests");
            chat.phone.start();
            check(chat.phone.sounds.size() == 2 && chat.phone.sound().playing, "only the second plays");
        }
    }

    private static void unsentAndRemovedMessagesStop() {
        try (Chat chat = new Chat(voice("v2", 2000), voice("v1", 1000))) {
            bubble(chat.row("v1")).play.performClick();
            chat.phone.start();
            chat.phone.gone.add("v1");
            chat.read(voice("v2", 2000), said("v1", "peer", "Robin", 1000, NativeInbox.KIND_VOICE, "", true));
            check(bubble(chat.row("v1")) == null, "an unsent message has no bubble");
            chat.phone.run();
            check(chat.phone.sound().released && Arrays.equals(chat.phone.sound().bytes, new byte[3]),
                    "and does not go on playing");
            bubble(chat.row("v2")).play.performClick();
            chat.phone.start();
            chat.phone.gone.add("v2");
            chat.phone.rows.forgetRemoved();
            chat.phone.run();
            check(chat.phone.sound().released, "an expired one stops too");
        }
    }

    private static void leavingTheChatStops() {
        try (Chat chat = new Chat(voice("v1", 1000))) {
            bubble(chat.row("v1")).play.performClick();
            chat.phone.start();
            chat.h.view.back();
            chat.settle();
            check(chat.phone.sound().released && chat.phone.tick == null, "leaving the chat stops it");
        }
        Chat turned = new Chat(voice("v1", 1000));
        bubble(turned.row("v1")).play.performClick();
        turned.phone.run();
        turned.close();
        check(turned.phone.sound().released, "and so does a screen made again, even while loading");
        turned.phone.sound().ready.run();
        check(!turned.phone.sound().playing, "which then never starts");
    }

    private static void theBarCanBeDragged() {
        try (Chat chat = new Chat(voice("v1", 1000))) {
            VoiceBubble bubble = bubble(chat.row("v1"));
            bubble.play.performClick();
            bubble.bar.dragForTest(250, true);
            chat.phone.start();
            check(chat.phone.sound().position == 2000, "a drag while loading chooses where it starts");
            SeekBar bar = bubble.bar;
            bar.dragForTest(750, false);
            chat.phone.sound().position = 100;
            chat.phone.tick.run();
            check(bar.getProgress() == 750, "a finger on the bar is not moved by the sound");
            bar.dragForTest(500, true);
            check(chat.phone.sound().position == 4000, "let go, it plays from there");
            bar.stepForTest(125);
            check(chat.phone.sound().position == 1000, "a key or TalkBack moves it too");
        }
    }

    private static void otherRowsKeepTheirLabel() {
        try (Chat chat = new Chat(false, voice("v1", 1000))) {
            check(bubble(chat.row("v1")) == null && says(chat.row("v1"), "Tap to open"), "without a player, the label");
        }
        NativeInbox.Message captioned = said("a1", "peer", "Robin", 1000, NativeInbox.KIND_AUDIO, "a caption", false);
        try (Chat chat = new Chat(captioned)) {
            LinearLayout row = chat.row("a1");
            check(bubble(row) != null && says(row, "a caption") && !says(row, "Tap to open"), "the caption stays");
            check("Play audio".equals(described(bubble(row).play)), "an audio file is named as one");
            chat.mediaParts = 2;
            LinearLayout several = chat.row("a1", row);
            check(bubble(several) == null && says(several, "2 attachments"), "several are still chosen from a list");
        }
    }

    private static int last(Chat chat) { return chat.h.adapter.getCount() - 1; }

    private static void typingIsABubbleAtTheEnd() {
        try (Chat chat = new Chat(text("t2", 2000), text("t1", 1000))) {
            View.announced.clear();
            int rows = chat.h.adapter.getCount();
            chat.typing = new String[] {"Robin"};
            chat.h.view.refreshSend();
            check(chat.h.adapter.getCount() == rows + 1, "one more row");
            View bubble = chat.h.adapter.getView(last(chat), null, chat.h.rows);
            check(child(bubble, TypingDots.class) != null && "Robin is typing…".equals(described(bubble)),
                    "the dots, named for TalkBack " + described(bubble));
            TextView picture = child(bubble, TextView.class);
            check(picture.getVisibility() == View.VISIBLE && "R".contentEquals(picture.getText()), "a group: the picture");
            check(!chat.h.banner.getText().toString().contains("typing"), "not in the header too");
            check(chat.h.adapter.time(last(chat)) == 0 && chat.h.adapter.find(null) < 0, "it is no message");
            check(View.announced.equals(Arrays.asList("Robin is typing…")), "said once " + View.announced);
            chat.h.view.refreshSend();
            chat.h.view.refreshSend();
            chat.read(text("t2", 2000), text("t1", 1000));
            check(View.announced.size() == 1 && chat.h.adapter.getCount() == rows + 1, "not at each update");
            View again = chat.h.adapter.getView(last(chat), bubble, chat.h.rows);
            check(again == bubble, "its row is reused");
            chat.typing = new String[0];
            chat.h.view.refreshSend();
            View one = chat.h.adapter.getView(last(chat), bubble, chat.h.rows);
            check(child(one, TextView.class).getVisibility() == View.INVISIBLE, "a one-to-one has no picture");
            check("Typing…".equals(described(one)), described(one));
            chat.typing = null;
            chat.h.view.refreshSend();
            check(chat.h.adapter.getCount() == rows, "gone when they stop");
            chat.typing = new String[] {"Robin"};
            chat.h.view.refreshSend();
            check(View.announced.size() == 3, "starting again is said again");
            chat.h.view.back();
            chat.settle();
            check(chat.h.adapter.getCount() == 1, "no bubble in the chat list");
        } finally { View.announced.clear(); }
    }

    private static void typingDoesNotMoveAReaderFurtherUp() {
        NativeInbox.Message[] page = new NativeInbox.Message[12];
        for (int i = 0; i < page.length; i++) page[i] = text("m" + (12 - i), (12 - i) * 1000L);
        try (Chat chat = new Chat(page)) {
            chat.h.rows.layout(0, 0, 240, 600);
            chat.h.rows.setSelectionFromTop(3, 0);
            chat.typing = new String[] {"Robin"};
            chat.h.view.refreshSend();
            chat.h.rows.layout(0, 0, 240, 600);
            check(chat.h.rows.getFirstVisiblePosition() == 3, "a reader further up stays "
                    + chat.h.rows.getFirstVisiblePosition());
            chat.typing = null;
            chat.h.view.refreshSend();
            chat.h.rows.layout(0, 0, 240, 600);
            check(chat.h.rows.getFirstVisiblePosition() == 3, "when it goes too");
            int end = chat.h.adapter.getCount() - 1;
            chat.h.rows.setSelectionFromTop(end, 0);
            chat.typing = new String[] {"Robin"};
            chat.h.view.refreshSend();
            chat.h.rows.layout(0, 0, 240, 600);
            check(chat.h.rows.getFirstVisiblePosition() == end + 1, "a reader at the newest sees it "
                    + chat.h.rows.getFirstVisiblePosition());
        }
    }

    private static void theDotsRunOnlyWhileDrawn() {
        try (Chat chat = new Chat(text("t1", 1000))) {
            chat.typing = new String[0];
            chat.h.view.refreshSend();
            TypingDots dots = child(chat.h.adapter.getView(last(chat), null, chat.h.rows), TypingDots.class);
            check(!dots.runDelayed(), "nothing is scheduled before it is drawn");
            check(dots.drawForTest() && dots.runDelayed(), "drawn, it asks for one more frame");
            check(!dots.runDelayed(), "and only one");
            ValueAnimator.enabledForTest = false;
            dots.drawForTest();
            check(!dots.runDelayed(), "no motion when animations are off");
            ValueAnimator.enabledForTest = true;
            dots.drawForTest();
            dots.windowVisibilityForTest(View.VISIBLE);
            check(dots.runDelayed(), "pending while drawn");
        } finally { ValueAnimator.enabledForTest = true; }
        check(TypingDots.lift(0) == 0 && TypingDots.lift(240) > 0.99f && TypingDots.lift(600) == 0, "one rise a round");
    }
}
