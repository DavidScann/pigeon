package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.drawable.GradientDrawable;
import android.view.View;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;
import org.messengpui.nativeapp.NativeSendFlow.Kind;

/** The composer's emoji and sticker panel, the folding buttons and the attachment sheet, on host doubles. */
public final class ComposerTest {
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    public static void main(String[] args) {
        panelAndKeyboard();
        theHandle();
        emojiPage();
        stickerPage();
        gifKey();
        namingWhoIsAnswered();
        keyboardAfterTheViewer();
        leaving();
        foldingButtons();
        cameraAndGallery();
        holdingTheMicrophone();
        holdingTheEmoji();
        pastingPictures();
        attachSheet();
        withoutAPanel();
        whatCountsAsALink();
        emoticonsBecomeEmoji();
        theCardOfALink();
        filesAboveTheBox();
        System.out.println("ComposerTest: " + assertions + " assertions passed");
    }

    private static void holdingTheEmoji() {
        List<String> said = new java.util.ArrayList<>();
        HoldToSize press = new HoldToSize(new HoldToSize.Holder() {
            @Override public boolean begin() { said.add("begin"); return true; }
            @Override public void send(int size) { said.add("send " + size); }
            @Override public void drop() { said.add("drop"); }
            @Override public void pop() { said.add("pop"); }
        }, 10);
        press.down(0, 0);
        check(press.up() && said.isEmpty(), "a short press is a tap");
        long[] held = {0, 1000, 1500, 3000, 4990};
        int[] sent = {1, 1, 2, 3, 3};
        for (int i = 0; i < held.length; i++) {
            said.clear();
            press.down(0, 0);
            press.rest(100);
            check(press.grow(100 + held[i]) == held[i] && !press.up(), "it grows for " + held[i]);
            check(said.toString().equals("[begin, send " + sent[i] + "]"), "sent after " + held[i] + ": " + said);
        }
        said.clear();
        press.down(0, 0);
        press.rest(0);
        press.grow(400);
        press.move(20, 0);
        check(press.leaving() && !press.up() && said.toString().equals("[begin, drop]"), "slid away sends nothing: " + said);
        said.clear();
        press.down(0, 0);
        press.rest(0);
        check(press.grow(5000) == -1 && press.grow(5100) == -1 && !press.up(), "it does not grow after the pop");
        check(said.toString().equals("[begin, pop]"), "popped, it sends nothing: " + said);
        float last = 0;
        for (int i = 0; i <= 100; i++) {
            float now = HoldToSize.swelled(i / 100f);
            check(now > last && now - last < (i == 0 ? 2 : 0.03f), "it grows without steps at " + i);
            last = now;
        }
        check(last > HoldToSize.scale(HoldToSize.LARGEST), "it pops beyond the largest size");
    }

    private static void whatCountsAsALink() {
        String[][] cases = {
            {"see https://example.org/a?b=1, ok", "https://example.org/a?b=1"}, {"(HTTP://Example.org)", "HTTP://Example.org"},
            {"www.example.org.", "www.example.org"}, {"example.org/a_(b)", "example.org/a_(b)"}, {"youtu.be/x two.org/y", "youtu.be/x"},
            {"yes.so", null}, {"done.Then go", null}, {"1/2 3.5/4", null}, {"me@example.org/x", null}, {"https://", null},
            {"https://localhost/", null}, {"www.org", null}, {"a..b/c", null}, {"", null}, {null, null},
        };
        for (String[] each : cases) check(java.util.Objects.equals(LinkDraft.first(each[0]), each[1]), "link in " + each[0]);
        check("https://youtu.be/x".equals(LinkDraft.address("youtu.be/x")), "a bare address is opened securely");
    }

    private static LinkDraft.Card card(String link) {
        return new LinkDraft.Card(link, "https://example.org/a", "example.org", "Title", "", null, 0, 0);
    }

    private static void theCardOfALink() {
        Composer screen = new Composer();
        String link = "https://example.org/a";
        screen.input.setText("see " + link);
        screen.linkRow().runDelayed();
        check(screen.links.size() == 1 && screen.links.get(0).equals(link), "the page is asked for once");
        check(screen.linkRow().getVisibility() == View.GONE, "nothing shows before it is known");
        screen.cards.get(0).accept(card(link));
        check(screen.linkRow().getVisibility() == View.VISIBLE, "the card shows before sending");
        screen.input.setText("see " + link + " now");
        screen.linkRow().runDelayed();
        check(screen.links.size() == 1 && screen.linkRow().getVisibility() == View.VISIBLE, "more words change nothing");
        screen.send();
        check(screen.sender.linked.size() == 1 && "Title".equals(screen.sender.linked.get(0).title), "it goes with the text");
        check(screen.linkRow().getVisibility() == View.GONE, "and leaves the box with it");

        // Taken off: the text goes alone, and the same link does not ask again until the box lost it.
        screen.input.setText(link);
        screen.linkRow().runDelayed();
        screen.cards.get(1).accept(card(link));
        screen.linkRow().leave.performClick();
        check(screen.linkRow().getVisibility() == View.GONE && !screen.wanted.get(1).getAsBoolean(), "taken off");
        screen.input.setText(link + " x");
        screen.linkRow().runDelayed();
        check(screen.links.size() == 2, "not asked again");
        screen.send();
        check(screen.sender.linked.size() == 1 && screen.sender.sent.contains(link + " x"), "sent without a card");
        // Sent before the page answered: the text does not wait, and a late card finds no box.
        screen.input.setText(link);
        screen.linkRow().runDelayed();
        screen.send();
        check(screen.links.size() == 3 && screen.sender.linked.size() == 1 && !screen.wanted.get(2).getAsBoolean(), "not waited for");
        // Another chat's box has no card of this one.
        screen.input.setText(link);
        screen.linkRow().runDelayed();
        screen.cards.get(3).accept(card(link));
        screen.bar.open("200");
        check(screen.linkRow().getVisibility() == View.GONE, "gone with its chat");
        screen.sender.checks.remove(0).accept(Kind.PLAIN);
        screen.input.setText(link);
        screen.linkRow().runDelayed();
        check(screen.links.size() == 4, "a plain chat asks nobody");
    }

    /** Files above the box, as {@link HeldRow} has them. */
    private static final class Held implements NativeSendBar.Carried {
        final View view = new View(new Context());
        final List<String> sent = new ArrayList<>();
        String thread, left = "";
        int files;
        Runnable changed;
        @Override public View view() { return view; }
        @Override public void shows(String thread) { this.thread = thread; }
        @Override public boolean any() { return thread != null && files > 0; }
        @Override public String send(String words) {
            sent.add(words);
            if (left != null) files = 0;
            return left == null ? null : left.isEmpty() ? "" : words;
        }
        @Override public void onChanged(Runnable listener) { changed = listener; }
        @Override public void wear(int ground, int ink, int quiet) {}
    }

    private static void filesAboveTheBox() {
        Composer screen = new Composer();
        Held held = new Held();
        screen.bar.carry(held);
        check(held.view.getVisibility() == View.GONE && "100".equals(held.thread), "nothing waits in the open chat");
        held.files = 2;
        held.changed.run();
        check(held.view.getVisibility() == View.VISIBLE && "Send".contentEquals(screen.entry.getChildAt(screen.entry.getChildCount() - 1).getContentDescription()),
                "an empty box sends files, not a reaction");
        check(screen.airplane, "and the key is drawn as for text");
        screen.send();
        check(held.sent.size() == 1 && held.sent.get(0).isEmpty() && screen.sender.sent.isEmpty()
                && held.view.getVisibility() == View.GONE, "they go without words");
        held.files = 1;
        held.changed.run();
        screen.input.setText(" look ");
        screen.send();
        check("look".equals(held.sent.get(1)) && screen.input.getText().length() == 0 && screen.sender.sent.isEmpty(),
                "the words go as the caption, once");
        held.files = 1;
        held.left = "words";
        screen.input.setText("read this");
        screen.send();
        check(screen.sender.sent.size() == 1 && screen.sender.sent.get(0).equals("read this")
                && screen.input.getText().length() == 0, "words no file can carry follow as a message");
        held.files = 1;
        held.left = null;
        screen.input.setText("kept");
        screen.send();
        check("kept".contentEquals(screen.input.getText()) && held.files == 1 && screen.sender.sent.size() == 1, "refused: all stays");
        screen.bar.startEdit("m", "old");
        check(held.view.getVisibility() == View.GONE, "an edit has no files");
        screen.bar.cancelEdit();
        check(held.view.getVisibility() == View.VISIBLE, "and they are back after it");
        screen.bar.open("200");
        check(held.thread == null || !held.thread.equals("100"), "not under another chat");
    }

    private static final class Sender implements NativeSendFlow.Sender {
        final List<Consumer<Kind>> checks = new ArrayList<>();
        final List<String> sent = new ArrayList<>();
        boolean online = true, answered;
        @Override public boolean allowed() { return true; }
        @Override public boolean online(Kind kind) { return online; }
        @Override public void checkThread(String id, Consumer<Kind> done) { checks.add(done); }
        @Override public long send(String thread, Kind kind, String text) { sent.add(text); return sent.size(); }
        @Override public NativeSendFlow.Outcome outcome(long request) {
            return answered ? new NativeSendFlow.Outcome("confirmed", null, 0) : null;
        }
        @Override public boolean live() { return true; }
        final List<LinkDraft.Card> linked = new ArrayList<>();
        @Override public long linked(String thread, Kind kind, String target, String text, LinkDraft.Card card) {
            linked.add(card);
            return 50 + linked.size();
        }
        final List<NativeSendFlow.File> files = new ArrayList<>();
        @Override public long sendFile(String thread, Kind kind, NativeSendFlow.File file) {
            files.add(file);
            return 100 + files.size();
        }
    }

    static final class Screen implements ComposerPanel.Host {
        int keyboard;
        Runnable moved;
        boolean landscape, hardware;
        final int[] sizes = new int[2];
        final List<String> recents = new ArrayList<>();
        String[] tones;
        Consumer<String> tone;
        final List<String> stickers = new ArrayList<>();
        int stickersClosed;
        @Override public int keyboard(View anchor) { return keyboard; }
        @Override public void watch(View anchor, Runnable changed) { moved = changed; }
        @Override public int screenHeight() { return 2000; }
        @Override public boolean landscape() { return landscape; }
        @Override public boolean hardwareKeyboard() { return hardware; }
        @Override public int remembered(boolean wide) { return sizes[wide ? 1 : 0]; }
        @Override public void remember(boolean wide, int px) { sizes[wide ? 1 : 0] = px; }
        @Override public List<String> recents() { return new ArrayList<>(recents); }
        @Override public void used(String emoji) { recents.remove(emoji); recents.add(0, emoji); }
        @Override public void tones(View cell, String[] choices, Consumer<String> chosen) { tones = choices; tone = chosen; }
        final List<String> gifs = new ArrayList<>();
        @Override public Runnable media(ComposerPanelState.Tab tab, String thread, NativeSendBar bar, long generation,
                LinearLayout into) {
            (tab == ComposerPanelState.Tab.GIFS ? gifs : stickers).add(thread + " " + generation);
            into.addView(new View(into.getContext()));
            return () -> stickersClosed++;
        }
    }

    private static void emoticonsBecomeEmoji() {
        Composer one = new Composer();
        one.input.typeForTest("hi :)");
        check(one.input.getText().toString().equals("hi :)"), "it may go on, as in an address");
        one.input.typeForTest("hi :) ");
        check(one.input.getText().toString().equals("hi \uD83D\uDE42 "), "it turns with the space after it");
        check(one.input.getSelectionEnd() == 6, "the cursor stays behind the space");
        one.input.dispatchKeyEvent(new android.view.KeyEvent(android.view.KeyEvent.ACTION_DOWN, android.view.KeyEvent.KEYCODE_DEL));
        check(one.input.getText().toString().equals("hi :) "), "deleting at once gives it back");
        one.input.typeForTest("hi :) a");
        check(one.input.getText().toString().equals("hi :) a"), "and it stays");
        one.input.typeForTest("");
        one.input.typeForTest("look :D and :) ");
        check(one.input.getText().toString().equals("look :D and :) "), "pasted text stays as it is");
        one.input.typeForTest(":3");
        one.input.typeForTest(":3 ");
        check(one.input.getText().toString().equals(":3 "), "a cat stays text");
        one.input.typeForTest("bye <3");
        one.send();
        check(one.sender.sent.toString().contains("bye \u2764\uFE0F"), "the last one turns when it is sent: " + one.sender.sent);
        one.emoticons = false;
        one.input.typeForTest(":)");
        one.input.typeForTest(":) ");
        check(one.input.getText().toString().equals(":) "), "turned off");
        CharSequence faces = DrawnFace.marked("\uD83D\uDE42 :3");
        Object[] span = ((android.text.SpannableString) faces).spans.get(0);
        check(span[0].equals(3) && span[1].equals(5) && faces.toString().endsWith(":3"), "a face over the text");
        check(((android.text.SpannableString) DrawnFace.marked("so :v")).spans.size() == 1, "and over the other one");
        check(DrawnFace.marked("5:3") instanceof String && EmojiText.isBig(":3") && EmojiText.isBig(":V") && !EmojiText.isBig(":3 :3"), "only where it stands by itself");
    }

    /** A composer on an encrypted chat, with the screen it stands on. */
    private static final class Composer implements NativeInboxView.Features {
        final Screen screen;
        final Sender sender = new Sender();
        final List<String> picks = new ArrayList<>();
        final List<Consumer<String>> popups = new ArrayList<>();
        final NativeSendBar bar;
        final LinearLayout root, entry;
        final TextView attach, emojis;
        final EditText input;

        Composer() { this(new Screen()); }

        Composer(Screen screen) {
            this.screen = screen;
            Context context = new Context();
            LinearLayout parent = new LinearLayout(context);
            bar = new NativeSendBar(context, parent, 1f, sender, () -> {}, this);
            root = (LinearLayout) parent.getChildAt(0);
            entry = (LinearLayout) root.getChildAt(1);
            attach = (TextView) entry.getChildAt(0);
            emojis = (TextView) entry.getChildAt(5);
            input = (EditText) entry.getChildAt(4);
            chat("100");
        }

        void chat(String thread) {
            bar.open(thread);
            sender.checks.remove(0).accept(Kind.ENCRYPTED);
        }

        boolean emoticons = true;
        @Override public boolean emoticons() { return emoticons; }

        boolean airplane;
        @Override public void styleComposer(TextView attach, TextView emoji, TextView mic, TextView send, boolean recording,
                boolean hasText, boolean editing) { airplane = hasText; }
        final List<String> links = new ArrayList<>();
        final List<java.util.function.BooleanSupplier> wanted = new ArrayList<>();
        final List<Consumer<LinkDraft.Card>> cards = new ArrayList<>();
        @Override public void linkCard(String link, java.util.function.BooleanSupplier still, Consumer<LinkDraft.Card> done) {
            links.add(link);
            wanted.add(still);
            cards.add(done);
        }
        void send() { entry.getChildAt(entry.getChildCount() - 1).performClick(); }
        LinkDraftRow linkRow() {
            LinearLayout status = (LinearLayout) root.getChildAt(0);
            for (int i = 0; i < status.getChildCount(); i++)
                if (status.getChildAt(i) instanceof LinkDraftRow) return (LinkDraftRow) status.getChildAt(i);
            throw new AssertionError("no row for a card");
        }

        @Override public ComposerPanel.Host panelHost() { return screen; }
        @Override public void avatar(TextView view, String key) {}
        @Override public void openMedia(NativeInbox.Message row) {}
        @Override public void pick(String thread, NativeSendBar from) { picks.add(thread); }
        @Override public void take(String thread, NativeSendBar from, boolean gallery) { picks.add(thread + (gallery ? " gallery" : " camera")); }
        /** What the microphone asked of the screen, in order. */
        final List<String> voice = new ArrayList<>();
        @Override public void voice(String thread, NativeSendBar from) { voice.add("tap"); }
        @Override public boolean voiceHold(String thread, NativeSendBar from) {
            voice.add("hold " + thread);
            from.voiceState(true);
            return true;
        }
        @Override public void voiceSend() { voice.add("send"); bar.voiceState(false); }
        @Override public void voiceStop() { voice.add("stop"); bar.voiceReview(null, "0:07"); }
        @Override public void voicePlay() { voice.add("play"); bar.voicePlays(true, .5f, "0:03"); }
        RecordBar record() { return (RecordBar) root.getChildAt(3); }
        @Override public void voiceDiscard() { voice.add("discard"); bar.voiceState(false); }
        final List<String> pictures = new ArrayList<>();
        @Override public boolean pasted(String thread, NativeSendBar from, List<android.net.Uri> handed,
                boolean only, Runnable release) {
            pictures.add(thread + " " + handed + (only ? "" : " files"));
            return false;
        }
        @Override public void pickEmoji(Consumer<String> chosen) { popups.add(chosen); }
        @Override public void dispose() {}
        @Override public int accent(String thread) { return 0; }
        @Override public void details(String thread, Runnable refresh, Runnable search) {}

        ComposerPanel panel() { return (ComposerPanel) root.getChildAt(2); }
        boolean panelShows() { return panel().getVisibility() == View.VISIBLE; }
        /** 0 the search, 1 to 3 the tabs, 4 the delete key. */
        PanelKey key(int at) {
            LinearLayout top = (LinearLayout) ((LinearLayout) panel().getChildAt(0)).getChildAt(1);
            return (PanelKey) (at == 0 ? top.getChildAt(0) : at < 4 ? ((LinearLayout) top.getChildAt(2)).getChildAt(at - 1)
                    : emojiPage().keys.getChildAt(emojiPage().keys.getChildCount() - 1));
        }
        EmojiGrid emojiPage() { return (EmojiGrid) panel().getChildAt(1); }
        LinearLayout stickerPage() { return (LinearLayout) panel().getChildAt(2); }
        /** The row a section's key goes to; 0 is that of the recents. */
        int section(int at) {
            emojiPage().keys.getChildAt(at).performClick();
            return emojiPage().topForTest();
        }
        TextView cell(int row, int at) { return (TextView) ((LinearLayout) emojiPage().viewForTest(row)).getChildAt(at); }
        String text() { return input.getText().toString(); }
    }

    private static void panelAndKeyboard() {
        Composer c = new Composer();
        check(!c.panelShows() && "Insert emoji".contentEquals(c.emojis.getContentDescription()), "no panel at first");

        // Nothing is known about this keyboard yet: the panel takes a guess, and the box gets the cursor.
        c.emojis.performClick();
        check(c.panelShows() && c.panel().heightForTest() == 320, "a guessed height, got " + c.panel().heightForTest());
        check(c.input.hasFocus() && c.popups.isEmpty(), "the cursor stays in the box and no pop-up opens");
        check("Show keyboard".contentEquals(c.emojis.getContentDescription()), "the emoji key now means the keyboard");

        // The keyboard is asked back: the panel holds the space until it is there.
        c.emojis.performClick();
        check(c.panelShows() && c.panel().heightForTest() == 320, "nothing moves before the keyboard arrives");
        c.screen.keyboard = 180;
        check(c.panel().heightForTest() == 0, "the keyboard takes the panel's place in the same pass");
        View.runPostedForTest();
        check(!c.panelShows() && "Insert emoji".contentEquals(c.emojis.getContentDescription()), "and the panel is gone");
        check(c.screen.sizes[0] == 180, "the keyboard's height is remembered, got " + c.screen.sizes[0]);

        // Under a keyboard the panel has no height, and it grows as the keyboard leaves.
        c.screen.keyboard = 260;
        c.screen.moved.run();
        c.emojis.performClick();
        check(c.panelShows() && c.panel().heightForTest() == 0, "no space beside the keyboard");
        c.screen.moved.run();
        check(c.panelShows(), "the keyboard that was already up does not close the panel");
        c.screen.keyboard = 0;
        c.screen.moved.run();
        check(c.panel().heightForTest() == 260, "the keyboard's own height, got " + c.panel().heightForTest());

        // A keyboard that never comes gives its space back.
        c.emojis.performClick();
        check(c.panel().runDelayed() && !c.panelShows(), "given up on");

        // Tapping the box asks for the keyboard too.
        c.emojis.performClick();
        c.input.performClick();
        c.screen.keyboard = 260;
        c.screen.moved.run();
        check(!c.panelShows(), "the tapped box brings the keyboard back");
        c.screen.keyboard = 0;
        c.screen.moved.run();

        // With a hardware keyboard one on the screen may still come, if it has been there before.
        c.screen.hardware = true;
        int seen = c.screen.sizes[0];
        c.emojis.performClick();
        c.emojis.performClick();
        check(seen > 0 && c.panelShows(), "a keyboard seen before is waited for");
        c.screen.keyboard = seen;
        c.screen.moved.run();
        check(!c.panelShows(), "and takes the panel's place");
        c.screen.keyboard = 0;
        c.screen.moved.run();

        // Where none was ever seen, the panel closes at once.
        c.screen.sizes[0] = 0;
        c.emojis.performClick();
        c.emojis.performClick();
        check(!c.panelShows(), "closed without waiting");

        // Turned sideways there is no remembered height, and the panel is shorter.
        c.screen.landscape = true;
        c.emojis.performClick();
        check(c.panel().heightForTest() == 320 && c.screen.sizes[1] == 0, "landscape guess is bounded by the screen");
    }

    private static void theHandle() {
        Composer c = new Composer();
        c.emojis.performClick();
        android.view.View handle = ((LinearLayout) c.panel().getChildAt(0)).getChildAt(0);
        java.util.function.BiConsumer<Integer, Float> touch = (action, y) -> handle.dispatchTouchEvent(
                new android.view.MotionEvent(action, 10, y, 0, 1));
        int down = android.view.MotionEvent.ACTION_DOWN, move = android.view.MotionEvent.ACTION_MOVE, up = android.view.MotionEvent.ACTION_UP;
        touch.accept(down, 1000f);
        touch.accept(move, 900f);
        check(c.panel().heightForTest() == 420, "the panel follows the finger, got " + c.panel().heightForTest());
        touch.accept(move, 600f);
        touch.accept(up, 600f);
        check(c.panel().heightForTest() == 720, "let go where it is");
        android.animation.ValueAnimator.lastForTest.advanceForTest(1);
        check(c.panel().heightForTest() == 1400, "and goes on up, got " + c.panel().heightForTest());
        check(c.bar.sendFile("100", c.bar.generation(), new NativeSendFlow.File("a.jpg", "image/jpeg", new byte[1], false, 1, 1, new byte[0])), "sent");
        android.animation.ValueAnimator.lastForTest.advanceForTest(1);
        check(c.panelShows() && c.panel().heightForTest() == 320, "what was sent is seen: the panel is low again");
        handle.performClick();
        android.animation.ValueAnimator.lastForTest.advanceForTest(1);
        check(c.panel().heightForTest() == 1400, "a tap pulls it up too");
        c.panel().close();
        c.emojis.performClick();
        check(c.panel().heightForTest() == 320, "opened again it is low");
        touch.accept(down, 1000f);
        touch.accept(move, 1200f);
        touch.accept(up, 1200f);
        check(!c.panelShows(), "pushed down it closes");
    }

    private static void emojiPage() {
        Composer c = new Composer();
        c.input.setText("ab");
        c.input.setSelection(1);
        c.attach.performClick();
        c.emojis.performClick();
        EmojiGrid grid = c.emojiPage();
        check(grid.rowForTest(0).equals("Smileys & people") && grid.keys.getChildAt(0).getVisibility() == View.GONE,
                "smileys first with no recents, and no key for them");
        String first = c.cell(1, 0).getText().toString();
        c.cell(1, 0).performClick();
        check(c.text().equals("a" + first + "b") && c.panelShows(), "inserted at the cursor, and the panel stays");
        c.cell(1, 1).performClick();
        check(c.text().equals("a" + first + c.cell(1, 1).getText() + "b"), "several in a row");
        check(c.screen.recents.size() == 2 && c.screen.recents.get(1).equals(first), "both are remembered");
        check(grid.rowForTest(0).equals("Smileys & people"), "the cells stay put while they are used");

        c.key(4).performClick();
        check(c.text().equals("a" + first + "b"), "delete takes the one before the cursor, got " + c.text());
        c.input.setText("abcd");
        c.input.setSelection(4);
        c.key(4).dispatchTouchEvent(new android.view.MotionEvent(android.view.MotionEvent.ACTION_DOWN));
        check(c.text().equals("abc") && c.key(4).runDelayed() && c.key(4).runDelayed() && c.text().equals("a"),
                "held, it goes on, got " + c.text());
        c.key(4).dispatchTouchEvent(new android.view.MotionEvent(android.view.MotionEvent.ACTION_UP));
        check(!c.key(4).runDelayed() && c.text().equals("a"), "until it is let go");

        c.panel().close();
        c.emojis.performClick();
        check(grid.rowForTest(0).equals("Recently used") && ((String[]) grid.rowForTest(1)).length == 2
                && c.cell(1, 1).getText().toString().equals(first) && c.cell(1, 2).getVisibility() == View.INVISIBLE,
                "a reopened panel starts on the recents, newest first");

        // One list holds every section, and the keys follow it.
        int emoji = 0, titles = 0;
        for (int row = 2; row < grid.rowsForTest(); row++) {
            if (grid.rowForTest(row) instanceof String) titles++;
            else emoji += ((String[]) grid.rowForTest(row)).length;
        }
        check(emoji == EmojiCatalog.total() && titles == EmojiCatalog.NAMES.length, "every emoji, got " + emoji);
        for (int i = 1; i <= EmojiCatalog.NAMES.length; i++) {
            int row = c.section(i);
            check(grid.rowForTest(row).equals(EmojiCatalog.NAMES[i - 1]) && grid.keys.getChildAt(i).isSelected()
                    && !grid.keys.getChildAt(i - 1).isSelected(), "the key of " + EmojiCatalog.NAMES[i - 1]);
        }
        android.widget.ListView list = (android.widget.ListView) grid.getChildAt(0);
        list.scrollToForTest(c.section(3) - 1);
        check(grid.keys.getChildAt(2).isSelected() && !grid.keys.getChildAt(3).isSelected(), "scrolled back into the section before");

        // Skin tones come only where the catalogue's emoji has them.
        c.input.setText("ab");
        TextView hand = null, plain = c.cell(3, 0);
        for (int row = 3; hand == null; row++) {
            if (!(grid.rowForTest(row) instanceof String[])) continue;
            for (int i = 0; i < ((String[]) grid.rowForTest(row)).length && hand == null; i++)
                if (c.cell(row, i).getText().toString().equals("\uD83D\uDC4B")) hand = c.cell(row, i);
        }
        check(hand.getContentDescription().toString().endsWith("Hold for skin tones") && hand.performLongClick(),
                "a long press offers tones");
        check(c.screen.tones.length == EmojiSearch.TONES.length, "all of them");
        String before = c.text();
        c.input.setSelection(before.length());
        c.screen.tone.accept(c.screen.tones[3]);
        check(c.text().equals(before + c.screen.tones[3]), "the chosen tone goes in");
        check(!plain.performLongClick(), "no tones, no long press");

        // The search key opens the pop-up, and what it picks goes into the same box.
        c.key(0).performClick();
        check(c.popups.size() == 1, "search pop-up");
        c.popups.get(0).accept("\uD83D\uDE00");
        check(c.text().endsWith("\uD83D\uDE00"), "searched emoji inserted");
        c.popups.clear();
        c.key(0).performClick();
        String open = c.text();
        c.chat("200");
        c.popups.get(0).accept("\uD83D\uDE00");
        check(c.text().isEmpty() && !open.isEmpty(), "a late answer does not go into another chat");
    }

    private static void stickerPage() {
        Composer c = new Composer();
        c.emojis.performClick();
        check(c.screen.stickers.isEmpty(), "no sticker is read until its tab is opened");
        c.key(2).performClick();
        long generation = c.bar.generation();
        check(c.screen.stickers.size() == 1 && c.screen.stickers.get(0).equals("100 " + generation), "read once");
        check(c.emojiPage().getVisibility() == View.GONE && c.stickerPage().getVisibility() == View.VISIBLE
                && c.key(2).isSelected() && !c.key(1).isSelected(), "sticker tab");
        c.bar.refresh();
        c.input.setText("typing");
        check(c.screen.stickers.size() == 1 && c.screen.stickersClosed == 0, "not read again for the same chat");
        ((TextView) c.entry.getChildAt(6)).performClick();
        check(c.sender.sent.size() == 1 && c.screen.stickers.size() == 1 && c.screen.stickersClosed == 0
                && c.panelShows(), "a send in flight keeps the tray up");
        check(c.bar.acceptsFile("100", generation) && c.bar.offersStickers("100", generation),
                "and more can follow before it is answered");
        c.sender.answered = true;
        c.bar.refresh();
        check(c.bar.acceptsFile("100", generation) && c.screen.stickers.size() == 1, "answered, with the same tray");

        c.bar.startReply(new NativeInbox.Message("m1", "100", "1", "hello", 1L));
        check(c.screen.stickersClosed == 0 && c.screen.stickers.size() == 1 && c.bar.acceptsFile("100", generation),
                "a reply takes stickers and files too");
        c.input.setText("");
        check(c.entry.getChildAt(0).getVisibility() == View.VISIBLE, "with the attachment key there");
        NativeSendFlow.File photo = new NativeSendFlow.File("a.jpg", "image/jpeg", new byte[1], false, 1, 1, new byte[0]);
        check(c.bar.sendFile("100", generation, photo) && "m1".equals(c.sender.files.get(0).reply), "a photo answers the message");
        check(c.bar.sendFile("100", generation, photo) && c.sender.files.get(1).reply == null && !c.bar.cancelMode(),
                "and takes the quote with it");

        c.key(1).performClick();
        check(c.screen.stickersClosed == 1 && c.stickerPage().getChildCount() == 0, "leaving the tab lets go");
        c.key(2).performClick();
        c.bar.closePanel();
        check(c.screen.stickersClosed == 2, "closing the panel lets go");

        c.bar.showStickers();
        check(c.panelShows() && c.screen.stickers.size() == 3, "the attachment sheet's choice opens the tab");
        c.bar.closePanel();
        c.bar.startReply(new NativeInbox.Message("m1", "100", "1", "hello", 1L));
        c.bar.showStickers();
        check(c.panelShows(), "for a reply as well");
        c.bar.closePanel();
        c.sender.online = false;
        c.bar.refresh();
        c.bar.showStickers();
        check(!c.panelShows(), "and does nothing where a sticker could not be sent");
    }

    /** The GIF tab is filled for this chat, and a picked GIF is an ordinary attachment. */
    private static void gifKey() {
        Composer c = new Composer();
        c.emojis.performClick();
        check("GIFs".contentEquals(c.key(3).getContentDescription()) && c.screen.gifs.isEmpty(),
                "nothing is asked before the tab is opened");
        c.key(3).performClick();
        long generation = c.bar.generation();
        check(c.screen.gifs.size() == 1 && c.screen.gifs.get(0).equals("100 " + generation) && c.screen.stickers.isEmpty(),
                "the GIFs are for this chat, and no sticker is read for them");
        check(c.panelShows() && c.key(3).isSelected() && !c.key(2).isSelected() && c.stickerPage().getChildCount() == 1, "GIF tab");
        c.key(2).performClick();
        check(c.screen.stickersClosed == 1 && c.screen.stickers.size() == 1 && c.stickerPage().getChildCount() == 1,
                "the stickers take the place of the GIFs, which are let go");
        c.key(3).performClick();
        check(c.screen.gifs.size() == 2 && c.key(3).isSelected(), "and back");

        // A GIF the search picked goes through the route of any picked video: the composer's own file send.
        NativeSendFlow.File video = new NativeSendFlow.File("giphy.mp4", "video/mp4", new byte[]{1, 2}, false, true, 2, 2,
                new byte[]{3});
        check(!c.bar.sendFile("200", generation, video) && !c.bar.sendFile("100", generation + 1, video)
                && c.sender.files.isEmpty(), "not into another chat, nor another composer generation");
        check(c.bar.sendFile("100", generation, video) && c.sender.files.size() == 1 && c.sender.files.get(0).gif,
                "an encrypted chat takes a video that plays as a GIF");
        c.sender.answered = true;
        c.bar.refresh();
        NativeSendFlow.File raw = new NativeSendFlow.File("giphy.gif", "image/gif", new byte[]{1, 2}, false, 2, 2, new byte[0]);
        check(!c.bar.sendFile("100", generation, raw) && c.sender.files.size() == 1,
                "an encrypted chat refuses a raw GIF, which has to be converted first");
    }

    /** The words of the one view under {@code root} that start like this, or null. */
    private static String shown(android.view.View root, String start) {
        if (root instanceof TextView && ((TextView) root).getText().toString().startsWith(start))
            return ((TextView) root).getText().toString();
        if (root instanceof android.view.ViewGroup) for (int i = 0; i < ((android.view.ViewGroup) root).getChildCount(); i++) {
            String found = shown(((android.view.ViewGroup) root).getChildAt(i), start);
            if (found != null) return found;
        }
        return null;
    }

    private static void namingWhoIsAnswered() {
        Composer c = new Composer();
        String[] name = {null};
        c.bar.namesAuthors(reply -> "1".equals(reply.sender) ? name[0] : "yourself");
        c.bar.startReply(new NativeInbox.Message("m1", "100", "1", "hello", 1L));
        check("Replying\nhello".equals(shown(c.root, "Replying")), "nobody is named while the name is not known");
        name[0] = " Robin ";
        c.bar.nameReply();
        check("Replying to Robin\nhello".equals(shown(c.root, "Replying")), "named once it is");
        c.bar.startReply(new NativeInbox.Message("m2", "100", "2", "mine", 2L));
        check("Replying to yourself\nmine".equals(shown(c.root, "Replying")), "your own message");
        c.bar.cancelMode();
        c.bar.nameReply();
        check(shown(c.root, "Replying") == null, "and nothing once it is dropped");
    }

    /** The viewer still has the focus when its Reply is pressed, and a keyboard asked for then never comes. */
    private static void keyboardAfterTheViewer() {
        Composer c = new Composer();
        android.view.ViewTreeObserver window = c.root.getViewTreeObserver();
        window.focusForTest(false);
        c.bar.startReply(new NativeInbox.Message("m1", "100", "1", "hello", 1L));
        c.input.clearFocus();
        c.bar.keyboardOnReturn();
        window.focusForTest(false);
        check(window.focusListenersForTest() == 1 && !c.input.hasFocus(), "it waits for the chat's window");
        window.focusForTest(true);
        View.runPostedForTest();
        check(window.focusListenersForTest() == 0 && c.input.hasFocus(), "and asks once when it is back");
        window.focusForTest(false);
        c.bar.keyboardOnReturn();
        c.bar.cancelMode();
        c.input.clearFocus();
        window.focusForTest(true);
        View.runPostedForTest();
        check(window.focusListenersForTest() == 0 && !c.input.hasFocus(), "not for a reply that was dropped");
    }

    private static void leaving() {
        Composer c = new Composer();
        c.emojis.performClick();
        check(c.bar.closePanel() && !c.panelShows() && !c.bar.closePanel(), "back closes it once");
        c.emojis.performClick();
        c.emojis.performClick();
        c.bar.choosing(true);
        check(c.root.getVisibility() == View.GONE, "hidden with the composer");
        check(!c.panel().runDelayed() && c.panelShows() && c.panel().heightForTest() == 320,
                "and as tall as before: no keyboard is waited for under message actions");
        c.bar.choosing(false);
        check(c.root.getVisibility() == View.VISIBLE && c.panelShows(), "back with it");
        c.key(2).performClick();
        c.chat("200");
        check(!c.panelShows() && c.screen.stickersClosed == 1, "another chat starts without it");
        c.emojis.performClick();
        c.bar.dispose();
        check(!c.panelShows(), "sign-out closes it");

        Composer offline = new Composer();
        offline.emojis.performClick();
        offline.sender.online = false;
        offline.bar.refresh();
        offline.key(2).performClick();
        check(offline.screen.stickers.isEmpty(), "nothing is read while sending is unavailable");
    }

    private static void touch(TextView mic, int action, float x, float y) {
        mic.dispatchTouchEvent(new android.view.MotionEvent(action, x, y, 0, 1));
    }

    private static void cameraAndGallery() {
        Composer c = new Composer();
        TextView camera = (TextView) c.entry.getChildAt(1), gallery = (TextView) c.entry.getChildAt(2);
        check("Open camera".contentEquals(camera.getContentDescription())
                && "Open photo gallery".contentEquals(gallery.getContentDescription()), "both keys are named");
        check(camera.getVisibility() == View.VISIBLE && gallery.getVisibility() == View.VISIBLE, "beside an empty box");
        camera.performClick();
        gallery.performClick();
        check(c.picks.equals(java.util.Arrays.asList("100 camera", "100 gallery")) && c.sender.sent.isEmpty(),
                "each asks for its own picture: " + c.picks);
        c.input.setText("a");
        check(camera.getVisibility() == View.GONE && gallery.getVisibility() == View.GONE, "text takes their room");
        c.input.setText("");
        check(camera.getVisibility() == View.VISIBLE, "an emptied box has them again");
        c.emojis.performClick();
        check(camera.getVisibility() == View.GONE && gallery.getVisibility() == View.GONE, "the open panel takes their room");
        android.content.res.Configuration screen = android.content.res.Configuration.current;
        int width = screen.screenWidthDp;
        screen.screenWidthDp = 340;
        try {
            camera = (TextView) new Composer().entry.getChildAt(1);
            check(camera.getVisibility() == View.GONE, "a narrow screen keeps the box readable");
        } finally {
            screen.screenWidthDp = width;
        }
    }

    private static void holdingTheMicrophone() {
        Composer c = new Composer();
        TextView mic = (TextView) c.entry.getChildAt(3);
        android.widget.TextView hint = (TextView) ((LinearLayout) c.root.getChildAt(0)).getChildAt(3);
        check("Record voice message".contentEquals(mic.getContentDescription()), "this is the microphone");

        touch(mic, android.view.MotionEvent.ACTION_DOWN, 0, 0);
        check(mic.isPressed() && c.voice.isEmpty(), "nothing yet");
        touch(mic, android.view.MotionEvent.ACTION_UP, 0, 0);
        check(c.voice.equals(java.util.Arrays.asList("tap")) && !mic.runDelayed(), "a tap is the tap, and no timer stays");

        c.voice.clear();
        touch(mic, android.view.MotionEvent.ACTION_DOWN, 0, 0);
        check(mic.runDelayed() && c.voice.equals(java.util.Arrays.asList("hold 100")), "held past the delay");
        check(hint.getVisibility() == View.GONE, "the bar says how it goes on, and the chat does not move");
        check(c.record().shows.equals("held") && c.entry.getAlpha() == 0, "the bar lies over the box");
        c.bar.voiceHeard(.5f, "0:03");
        check(c.record().heard == 1 && c.record().clock.equals("0:03"), "the sound and the time go on");
        touch(mic, android.view.MotionEvent.ACTION_MOVE, -200, 0);
        check(hint.getText().toString().isEmpty() && c.record().leaving, "slid away");
        touch(mic, android.view.MotionEvent.ACTION_UP, -200, 0);
        check(c.voice.equals(java.util.Arrays.asList("hold 100", "discard"))
                && View.announced.remove("Recording deleted") && c.sender.sent.isEmpty()
                && !c.record().showing() && c.entry.getAlpha() == 1, "nothing kept, and the box is back");

        c.voice.clear();
        touch(mic, android.view.MotionEvent.ACTION_DOWN, 0, 0);
        mic.runDelayed();
        c.bar.voiceHeard(0, "0:04");
        try { Thread.sleep(HoldToRecord.MIN_MILLIS + 50); } catch (InterruptedException stopped) { throw new AssertionError(stopped); }
        touch(mic, android.view.MotionEvent.ACTION_UP, 0, 0);
        check(c.voice.equals(java.util.Arrays.asList("hold 100", "send")) && hint.getVisibility() == View.GONE,
                "let go: sent, and no hint left behind");

        // Slid up, it goes on without the finger, until a button ends it.
        c.voice.clear();
        touch(mic, android.view.MotionEvent.ACTION_DOWN, 0, 0);
        mic.runDelayed();
        touch(mic, android.view.MotionEvent.ACTION_MOVE, 0, -40);
        check(c.record().up > .5f && c.record().shows.equals("held"), "on the way to the lock");
        touch(mic, android.view.MotionEvent.ACTION_MOVE, 0, -80);
        touch(mic, android.view.MotionEvent.ACTION_UP, 0, -80);
        check(c.record().shows.equals("locked") && c.voice.equals(java.util.Arrays.asList("hold 100"))
                && hint.getVisibility() == View.GONE, "locked: letting go neither sends nor deletes");
        c.record().control.stop();
        check(c.record().shows.equals("review") && c.record().clock.equals("0:07"), "stopped, to be heard first");
        c.record().control.play();
        check(c.record().playing && c.record().clock.equals("0:03"), "and it is");
        check(!c.bar.acceptsFile("100", c.bar.generation()), "nothing else goes out meanwhile");
        c.record().control.send();
        check(c.voice.equals(java.util.Arrays.asList("hold 100", "stop", "play", "send")) && !c.record().showing()
                && c.entry.getAlpha() == 1, "then sent");
        // Started with a tap it stands there at once.
        c.bar.voiceState(true);
        check(c.record().shows.equals("locked"), "a tap needs no finger");
        c.chat("100");
        check(!c.record().showing(), "leaving the chat ends it");

        // A touch the system takes away, an incoming call for one, ends the recording and keeps nothing.
        c.voice.clear();
        touch(mic, android.view.MotionEvent.ACTION_DOWN, 0, 0);
        mic.runDelayed();
        touch(mic, android.view.MotionEvent.ACTION_CANCEL, 0, 0);
        check(c.voice.equals(java.util.Arrays.asList("hold 100", "discard"))
                && View.announced.remove("Recording deleted"), "a lost touch, not a release");

        // Leaving the chat or the screen before the delay: the timer starts nothing.
        for (boolean away : new boolean[] {false, true}) {
            Composer left = new Composer();
            TextView button = (TextView) left.entry.getChildAt(3);
            touch(button, android.view.MotionEvent.ACTION_DOWN, 0, 0);
            if (away) left.bar.pauseTyping();
            else left.chat("200");
            check(!button.runDelayed() && left.voice.isEmpty(), "no recording after the chat or screen went");
        }
        c.voice.clear();
        touch(mic, android.view.MotionEvent.ACTION_DOWN, 0, 0);
        mic.runDelayed();
        c.bar.pauseTyping();
        check(c.voice.equals(java.util.Arrays.asList("hold 100", "discard")), "leaving the screen ends it");
        touch(mic, android.view.MotionEvent.ACTION_UP, 0, 0);
        check(c.voice.size() == 2, "and letting go then does nothing");

        // Under touch exploration the listener stands aside, so the button is only tapped.
        android.view.accessibility.AccessibilityManager reader = new android.view.accessibility.AccessibilityManager();
        reader.exploring = true;
        Context.readerForTest = reader;
        c.voice.clear();
        check(!mic.dispatchTouchEvent(new android.view.MotionEvent(android.view.MotionEvent.ACTION_DOWN, 0, 0, 0, 1))
                && !mic.runDelayed() && !mic.dispatchTouchEvent(
                        new android.view.MotionEvent(android.view.MotionEvent.ACTION_UP, 0, 0, 0, 1))
                && c.voice.isEmpty(), "touch exploration keeps the tap way");
        Context.readerForTest = null;
    }

    private static void pastingPictures() {
        Composer c = new Composer();
        android.content.ClipboardManager clipboard = new android.content.ClipboardManager();
        Context.clipboardForTest = clipboard;
        android.content.ClipData.Item one = new android.content.ClipData.Item(android.net.Uri.parse("content://clip/1"));
        android.content.ClipData.Item two = new android.content.ClipData.Item(android.net.Uri.parse("content://clip/2"));

        // Nothing there, and plain text, are the box's own to paste.
        c.input.onTextContextMenuItem(android.R.id.paste);
        check(c.input.menuForTest == android.R.id.paste && c.pictures.isEmpty(), "an empty clipboard");
        android.content.ClipData.Item words = new android.content.ClipData.Item("words", null, null, null);
        android.content.ClipData.Item page = new android.content.ClipData.Item(null, "<b>words</b>", null, one.getUri());
        android.content.ClipData.Item link = new android.content.ClipData.Item(android.net.Uri.parse("https://example.org/a"));
        for (android.content.ClipData.Item item : new android.content.ClipData.Item[] {words, page, link}) {
            c.input.menuForTest = 0;
            clipboard.clip = new android.content.ClipData(
                    new android.content.ClipDescription("", new String[] {"text/html", "image/png"}), item);
            c.input.onTextContextMenuItem(android.R.id.paste);
            check(c.input.menuForTest == android.R.id.paste && c.pictures.isEmpty(), "words and links are pasted as text");
        }

        c.input.menuForTest = 0;
        clipboard.clip = new android.content.ClipData(
                new android.content.ClipDescription("", new String[] {"image/png"}), one, two);
        check(c.input.onTextContextMenuItem(android.R.id.paste) && c.input.menuForTest == 0, "pictures are taken");
        check(c.pictures.equals(java.util.Arrays.asList("100 [content://clip/1, content://clip/2]")),
                "for the open chat: " + c.pictures);
        String[][] said = {{"image/png", "text/uri-list"}, {"application/pdf", "text/uri-list"}, {"text/plain"},
                {"text/uri-list"}, {"image/png", "video/mp4"}, {}};
        for (int i = 0; i < said.length; i++) {
            c.pictures.clear();
            clipboard.clip = new android.content.ClipData(new android.content.ClipDescription("", said[i]), one);
            check(c.input.onTextContextMenuItem(android.R.id.paste) && c.pictures.equals(
                    java.util.Collections.singletonList("100 [content://clip/1]" + (i == 0 ? "" : " files"))),
                    "a copied file, " + java.util.Arrays.toString(said[i]) + ": " + c.pictures);
        }
        check(c.input.getText().length() == 0 && c.sender.sent.isEmpty(), "nothing typed and nothing sent");
        c.input.onTextContextMenuItem(android.R.id.pasteAsPlainText);
        check(c.input.menuForTest == android.R.id.pasteAsPlainText && c.pictures.size() == 1,
                "paste as plain text is left alone");
        Context.clipboardForTest = null;
    }

    private static void foldingButtons() {
        Composer c = new Composer();
        View camera = c.entry.getChildAt(1);
        check(c.attach.getVisibility() == View.VISIBLE && camera.getVisibility() == View.VISIBLE, "an empty box has them all");
        c.input.setText("h");
        check(c.attach.getVisibility() == View.VISIBLE && camera.getVisibility() == View.GONE
                && c.emojis.getVisibility() == View.VISIBLE
                && "More options".contentEquals(c.attach.getContentDescription()),
                "text folds them behind one arrow, and the emoji key stays in the box");
        c.attach.performClick();
        check(c.picks.isEmpty() && camera.getVisibility() == View.VISIBLE
                && !"More options".contentEquals(c.attach.getContentDescription()), "the arrow brings them back");
        c.attach.performClick();
        check(c.picks.size() == 1 && c.picks.get(0).equals("100"), "and then the button attaches");
        c.input.setText("hi");
        check(camera.getVisibility() == View.GONE, "typing folds them again");
        c.input.setText("");
        check(camera.getVisibility() == View.VISIBLE && !"More options".contentEquals(c.attach.getContentDescription()),
                "an empty box has them back");

        // Attach with the panel open closes the panel first.
        c.input.setText("");
        c.emojis.performClick();
        c.attach.performClick();
        check(!c.panelShows() && c.picks.size() == 2, "the panel gives way to the attachment choices");

        c.bar.startEdit("m1", "old words");
        check(c.attach.getVisibility() == View.GONE && c.emojis.getVisibility() == View.VISIBLE && c.picks.size() == 2,
                "nothing to attach while editing, and no arrow that opens onto nothing");
        c.bar.cancelMode();
        check(c.attach.getVisibility() == View.VISIBLE, "attach returns after the edit");
    }

    private static void attachSheet() {
        List<AttachChoices.Kind> chosen = new ArrayList<>();
        List<AttachChoices.Kind> drawn = new ArrayList<>();
        LinearLayout sheet = AttachSheet.content(new Context(), Palette.LIGHT, 1f, AttachChoices.heading(false),
                AttachChoices.of(false, true, false), kind -> {
                    drawn.add(kind);
                    return new GradientDrawable();
                }, chosen::add);
        check(((TextView) sheet.getChildAt(0)).getText().toString().equals("Attach without end-to-end encryption"), "says so");
        check(sheet.getChildCount() == 7 && drawn.size() == 6, "a row and an icon each, got " + sheet.getChildCount());
        LinearLayout photos = (LinearLayout) sheet.getChildAt(2);
        LinearLayout words = (LinearLayout) photos.getChildAt(1);
        check(((TextView) words.getChildAt(0)).getText().toString().equals("Photos & videos")
                && ((TextView) words.getChildAt(1)).getText().toString().equals("Up to 10 at once, 25 MB each"), "the limit is under its choice");
        check(photos.getContentDescription().toString().startsWith("Photos & videos. "), "read as one row");
        check(photos.performClick() && chosen.size() == 1 && chosen.get(0) == AttachChoices.Kind.PHOTOS, "its own choice");
    }

    private static void withoutAPanel() {
        Sender sender = new Sender();
        List<Consumer<String>> popups = new ArrayList<>();
        Context context = new Context();
        LinearLayout parent = new LinearLayout(context);
        NativeSendBar bar = new NativeSendBar(context, parent, 1f, sender, () -> {}, new NativeInboxView.Features() {
            @Override public void avatar(TextView view, String key) {}
            @Override public void openMedia(NativeInbox.Message row) {}
            @Override public void pick(String thread, NativeSendBar from) {}
            @Override public void pickEmoji(Consumer<String> chosen) { popups.add(chosen); }
            @Override public void dispose() {}
            @Override public int accent(String thread) { return 0; }
            @Override public void details(String thread, Runnable refresh, Runnable search) {}
        });
        bar.open("100");
        sender.checks.remove(0).accept(Kind.PLAIN);
        LinearLayout root = (LinearLayout) parent.getChildAt(0);
        ((LinearLayout) root.getChildAt(1)).getChildAt(5).performClick();
        check(root.getChildCount() == 3 && popups.size() == 1 && !bar.closePanel(), "a host with no panel keeps the pop-up");
    }
}
