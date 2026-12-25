package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.Rect;
import android.view.View;
import android.view.ViewGroup;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Random;

/**
 * Chat themes: which colors are used at all, and how an open chat's rows wear them. Made-up names and
 * text only. Nothing here measures a real screen or draws a real pixel.
 */
public final class ThemeViewTest {
    private static final String OWNER = "owner", GROUP = "group";
    private static final long MINUTE = 60_000;
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    private static final int RED = 0xffb00020, BLUE = 0xff1a237e, PALE = 0xfffff3c4, MINT = 0xffd7f5dd;

    private static String colors(int fallback, String own, String other, String ground, String picture) {
        return colors(fallback, own, other, ground, picture, "");
    }

    private static String colors(int fallback, String own, String other, String ground, String picture, String parts) {
        return fallback + "\t" + own + "\t" + other + "\t" + ground + "\t" + picture + "\t" + parts;
    }

    private static String list(int... stops) {
        StringBuilder out = new StringBuilder();
        for (int stop : stops) out.append(out.length() == 0 ? "" : ",").append(stop);
        return out.toString();
    }

    private static ChatTheme theme(String light, String dark) {
        Map<Long, ChatTheme> read = ChatTheme.parse(new String[]{ "7\tMade up\t" + light + "\t" + dark });
        check(read.size() == 1, "the line reads");
        return read.get(7L);
    }

    private static ThemeLook look(boolean night) {
        return ThemeLook.of(theme(colors(RED, list(RED, BLUE), list(PALE, MINT), list(BLUE, BLUE), ""),
                colors(BLUE, list(BLUE, RED), "", "", "")), night);
    }

    private static void linesThatDoNotReadAreLeftOut() {
        String good = colors(RED, list(RED, BLUE), "", "", "");
        Map<Long, ChatTheme> read = ChatTheme.parse(new String[]{
                "1\tone\t" + good + "\t" + good, "two\tbad id\t" + good + "\t" + good,
                "0\tno id\t" + good + "\t" + good, "3\tshort\t" + good, null,
                "4\tno color\t" + colors(0, "", "", "", "") + "\t" + good,
                "5\tbad stop\t" + colors(RED, "1,x", "", "", "") + "\t" + good,
                "6\tfive\t" + good + "\t" + good });
        check(read.keySet().equals(new java.util.LinkedHashSet<>(Arrays.asList(1L, 6L))), "only whole lines, in order");
        check(read.get(1L).colors(false).own.length == 2, "the stops");
        check(ChatTheme.parse(null).isEmpty(), "no answer, no themes");
        int[] many = new int[40];
        Arrays.fill(many, RED);
        ChatTheme long_ = theme(colors(RED, list(many), "", "", ""), good);
        check(long_.colors(false).own.length == 16, "a gradient is bounded");
    }

    /** Every gradient that is used reads at every point, sampled here without the rule's own arithmetic. */
    private static void textReadsAtEveryPointOfEveryGradientUsed() {
        Random random = new Random(7);
        int kept = 0, moved = 0;
        for (int trial = 0; trial < 1500; trial++) {
            int[] stops = new int[2 + random.nextInt(4)];
            int base = random.nextInt(0x1000000);
            for (int i = 0; i < stops.length; i++) {
                int stop = 0xff000000;
                for (int shift = 0; shift <= 16; shift += 8) {
                    int channel = (base >> shift & 0xff) + (trial % 2 == 0 ? random.nextInt(241) - 120
                            : random.nextInt(61) - 30);
                    stop |= Math.max(0, Math.min(255, channel)) << shift;
                }
                stops[i] = stop;
            }
            ThemeLook.Fill fill = ThemeLook.fill(stops);
            // A gradient that reads as it is stays as it is.
            if (Arrays.equals(fill.colors, stops)) kept++;
            else {
                moved++;
                for (int ink : new int[]{ 0xffffffff, 0xff111111, 0xff000000 }) {
                    check(ThemeLook.lowest(ink, stops) < 4.5, "moved without need, trial " + trial);
                }
                check(fill.colors.length == stops.length, "every stop is kept");
            }
            for (int point = 0; point <= 2000; point++) {
                double at = point / 2000.0 * (stops.length - 1);
                int from = Math.min(stops.length - 2, (int) at);
                int color = 0xff000000;
                for (int shift = 0; shift <= 16; shift += 8) {
                    int a = fill.colors[from] >> shift & 0xff, b = fill.colors[from + 1] >> shift & 0xff;
                    color |= (int) Math.round(a + (b - a) * (at - from)) << shift;
                }
                if (Palette.contrast(fill.ink, color) < 4.5) {
                    check(false, "4.5:1 along the gradient, trial " + trial + " got " + Palette.contrast(fill.ink, color));
                }
            }
        }
        check(kept > 200 && moved > 200, "both answers were met: " + kept + " and " + moved);
        for (int i = 0; i < 2000; i++) {
            int one = 0xff000000 | random.nextInt(0x1000000);
            check(ThemeLook.fill(new int[]{ one }).colors[0] == one, "one color is never changed");
        }
    }

    private static void aGradientNothingReadsOnIsMovedAsLittleAsItNeeds() {
        ThemeLook look = ThemeLook.of(theme(
                colors(RED, list(0xff7b2ff7, 0xfff107a3), list(0xff222222, 0xffffffff, 0xfff4f4f4, 0xffffffff), "", ""),
                colors(PALE, "", "", "", "")), false);
        check(look.own.colors.length == 2 && look.own.ink == 0xffffffff, "our gradient stays, under white text");
        for (int i = 0; i < 2; i++) {
            int was = i == 0 ? 0xff7b2ff7 : 0xfff107a3;
            for (int shift = 0; shift <= 16; shift += 8) {
                int gone = (was >> shift & 0xff) - (look.own.colors[i] >> shift & 0xff);
                check(gone >= 0 && gone <= 24, "a little darker, by " + gone);
            }
        }
        check(look.other.colors.length == 4 && ThemeLook.lowest(look.other.ink, look.other.colors) >= 4.5,
                "their gradient stays too");
        ThemeLook dark = ThemeLook.of(theme(colors(RED, "", "", "", ""), colors(PALE, "", "", "", "")), true);
        check(dark.accent == PALE && Palette.contrast(dark.accentInk, PALE) >= 4.5, "the dark variant");
    }

    private static void aBackgroundIsVeiledOnlyUntilTheWordsOnItAreSeen() {
        Random random = new Random(11);
        int clear = 0;
        for (int ink : new int[]{ 0xffffffff, 0xff000000 }) {
            for (int trial = 0; trial < 300; trial++) {
                int a = random.nextInt(0x1000000), b = random.nextInt(0x1000000), low = 0xff000000, high = 0xff000000;
                for (int shift = 0; shift <= 16; shift += 8) {
                    low |= Math.min(a >> shift & 0xff, b >> shift & 0xff) << shift;
                    high |= Math.max(a >> shift & 0xff, b >> shift & 0xff) << shift;
                }
                int veil = ThemeLook.veil(ink, low, high);
                if (veil == 0) clear++;
                for (int sample = 0; sample < 40; sample++) {
                    int color = 0xff000000;
                    for (int shift = 0; shift <= 16; shift += 8) {
                        int least = low >> shift & 0xff, most = high >> shift & 0xff;
                        color |= (sample == 0 ? least : sample == 1 ? most
                                : least + random.nextInt(most - least + 1)) << shift;
                    }
                    int ground = ThemeLook.over(ThemeLook.veilOf(ink), color, veil);
                    if (Palette.contrast(ink, ground) < 3) check(false, "veiled ground, trial " + trial);
                }
                assertions++;
            }
        }
        check(clear > 50, "a background that needs no veil has none: " + clear);
        // A pale green with dark red in it, and a night blue with grey: both shown as they are.
        check(ThemeLook.veil(0xff000000, 0xff9b6466, 0xffebf0a8) == 0, "a light picture at full strength");
        check(ThemeLook.veil(0xffffffff, 0xff20303a, 0xff728691) == 0, "a dark one too");
        int[] pixels = new int[64];
        Arrays.fill(pixels, 0xff808080);
        pixels[0] = 0xffffffff;
        int[] found = ThemeLook.extremes(pixels, 8, 8, 4);
        check((found[0] & 0xff) == 0x80 && (found[1] & 0xff) == 0x87, "a stray pixel is averaged into its block");
        int[] half = new int[64];
        for (int i = 0; i < half.length; i++) half[i] = i < 32 ? 0xff000000 : 0xffffffff;
        found = ThemeLook.extremes(half, 8, 8, 4);
        check(found[0] == 0xff000000 && found[1] == 0xffffffff, "a dark half and a light half are both seen");
    }

    private static void theHeaderAndTheMessageBoxWearTheThemesOwnColors() {
        int bar = 0xffebf0a8, line = 0xffecf0b0, keys = 0xff6b9f4b, box = 0xffffffff, boxKeys = 0xff0000c0;
        ThemeLook own = ThemeLook.of(theme(colors(RED, list(BLUE, BLUE), "", list(MINT, MINT), "",
                list(bar, 0xff112211, line, keys, box, boxKeys, 0x0d000000, 0xffffffff, 0)),
                colors(BLUE, "", "", "", "")), false);
        check(own.bar == bar && own.barInk == 0xff112211, "the header's own ground and name");
        check(Palette.contrast(own.barLine, bar) >= 4.5, "a line that could not be read is moved until it can");
        check(own.barKeys != keys && Palette.contrast(own.barKeys, bar) >= 3, "so is a button");
        check(own.box == box && own.boxKeys == boxKeys, "the message box and its buttons");
        check(own.field == 0xfff2f2f2, "a see-through field is seen over the box: " + Integer.toHexString(own.field));
        check(own.accent == BLUE, "voice messages go with the bubbles, not with the theme's plain color");

        ThemeLook bare = ThemeLook.of(theme(colors(RED, "", "", list(BLUE, BLUE), ""), colors(BLUE, "", "", "", "")), false);
        check(bare.bar == BLUE && bare.box == BLUE && bare.barInk == 0xffffffff, "without them, the background's");
        check(bare.groundInk == 0xffffffff, "a dark background has white words, also by day");
        ThemeLook none = ThemeLook.of(theme(colors(RED, "", "", "", ""), colors(BLUE, "", "", "", "")), true);
        check(none.bar == Palette.DARK.background && none.box == Palette.DARK.background, "nor a background: the screen's");

        Random random = new Random(5);
        for (int trial = 0; trial < 2000; trial++) {
            int[] parts = new int[9];
            for (int i = 0; i < 9; i++) parts[i] = random.nextInt(4) == 0 ? 0 : random.nextInt();
            ThemeLook any = ThemeLook.of(theme(colors(RED, list(random.nextInt() | 0xff000000), "", "", "", list(parts)),
                    colors(BLUE, "", "", "", "")), trial % 2 == 0);
            check(any.bar >>> 24 == 255 && any.box >>> 24 == 255 && any.field >>> 24 == 255, "grounds hide what is behind");
            check(Palette.contrast(any.barInk, any.bar) >= 4.5 && Palette.contrast(any.barLine, any.bar) >= 4.5
                    && Palette.contrast(any.boxInk, any.box) >= 4.5 && Palette.contrast(any.fieldInk, any.field) >= 4.5
                    && Palette.contrast(any.fieldHint, any.field) >= 4.5, "every word reads, trial " + trial);
            check(Palette.contrast(any.barKeys, any.bar) >= 3 && Palette.contrast(any.boxKeys, any.box) >= 3,
                    "every button is seen, trial " + trial);
            check(ThemeLook.lowest(any.own.ink, any.own.colors) >= 3, "and so is a message, trial " + trial);
        }
    }

    private static void aListKeptWithoutThePartsIsWornAndReadAgain() {
        String old = RED + "\t\t\t\t";
        Kept kept = new Kept();
        kept.onPhone = new String[]{ "1\tone\t" + old + "\t" + old };
        ChatThemes themes = new ChatThemes(kept, kept);
        check(themes.missing(GROUP, false) == 0, "a chat with no theme misses none");
        kept.named.put(GROUP, 1L);
        check(themes.look(GROUP, false, false).accent == RED, "worn as it is");
        check(themes.missing(GROUP, false) == 1 && themes.missing(GROUP, true) == 0, "but its parts are missing");
        kept.onServer = new String[]{ listed(1, "one", RED) };
        check(themes.fetch() && themes.missing(GROUP, false) == 0, "until the list is read again");
        kept.named.put(GROUP, 55L);
        check(themes.missing(GROUP, false) == 55 && kept.asked == 1, "one the list does not hold is missing too");
    }

    /** The phone's kept choices and the server's list, both made up. */
    private static final class Kept implements ChatThemes.Store, ChatThemes.Source {
        final Map<String, Long> choices = new HashMap<>();
        String[] onPhone = new String[0], onServer;
        final Map<String, Long> named = new HashMap<>();
        int read, asked;

        @Override public long get(String key) { return choices.containsKey(key) ? choices.get(key) : 0; }
        @Override public void put(String key, long id) {
            if (id > 0) choices.put(key, id);
            else choices.remove(key);
        }
        @Override public String[] cached() { read++; return onPhone; }
        @Override public String[] fetch() { asked++; return onServer; }
        String[] wornOnPhone = new String[0];
        final Map<Long, String> single = new HashMap<>();
        @Override public String[] cachedWorn() { return wornOnPhone; }
        @Override public String[] fetch(long id) {
            asked++;
            return single.containsKey(id) ? new String[]{ single.get(id) } : null;
        }
        @Override public long named(String thread) { return named.containsKey(thread) ? named.get(thread) : 0; }
    }

    private static String listed(long id, String name, int color) {
        String variant = colors(color, "", "", "", "");
        return id + "\t" + name + "\t" + variant + "\t" + variant;
    }

    private static void theListIsKeptAndAFailedAnswerChangesNothing() {
        Kept kept = new Kept();
        kept.onPhone = new String[]{ listed(1, "one", RED) };
        ChatThemes themes = new ChatThemes(kept, kept);
        check(kept.read == 0, "nothing is read before it is needed");
        check(themes.list().containsKey(1L) && themes.list().size() == 1 && kept.read == 1, "read once");
        check(kept.asked == 0, "and nothing is asked by itself");
        check(!themes.fetch() && themes.list().size() == 1, "no answer leaves the kept list");
        kept.onServer = new String[0];
        check(!themes.fetch() && themes.list().size() == 1, "nor does an empty one");
        kept.onServer = new String[]{ listed(2, "two", BLUE), listed(3, "", RED) };
        check(themes.fetch() && themes.list().keySet().toString().equals("[2, 3]"), "the new list takes its place");
        check(themes.names().get(2L).equals("two") && themes.names().get(3L).equals("Theme 2"), "each has a name");
    }

    private static void aChatWearsThisPhonesChoiceThenEveryones() {
        Kept kept = new Kept();
        kept.onPhone = new String[]{ listed(1, "one", RED), listed(2, "two", BLUE) };
        ChatThemes themes = new ChatThemes(kept, kept);
        check(themes.look(GROUP, false, false) == null, "no choice, no theme");
        kept.named.put(GROUP, 1L);
        ThemeLook everyones = themes.look(GROUP, false, false);
        check(everyones.accent == RED, "the theme the chat's row named");
        check(themes.look(GROUP, false, false) == everyones, "the same object while nothing changes");
        check(themes.look(GROUP, true, false) != everyones, "dark is another look");
        check(themes.look(GROUP, false, true) == null, "a colour picked here goes before it");
        check(themes.look(null, false, false) == null, "no chat, no theme");

        themes.pick(GROUP, 2);
        check(themes.look(GROUP, false, false).accent == BLUE, "a theme picked here goes before everyone's");
        themes.pick(GROUP, 99);
        check(themes.look(GROUP, false, false).accent == RED, "a choice the list no longer holds gives way");
        themes.pick(GROUP, 0);

        // Offline: no row says anything, and what was last said is still worn.
        kept.named.clear();
        check(themes.look(GROUP, false, false).accent == RED, "kept for offline");
        kept.named.put(GROUP, -1L);
        check(themes.look(GROUP, false, false) == null && themes.chosenForEveryone(GROUP) == 0,
                "a row that names none ends it");
        kept.named.clear();
        check(themes.look(GROUP, false, false) == null, "for good");
        kept.named.put(GROUP, 55L);
        check(themes.look(GROUP, false, false) == null && kept.asked == 0, "an unknown theme asks nothing");

        // One made for the chat is in no list. It is read by its ID, worn, and never offered.
        check(themes.missing(GROUP, false) == 55 && themes.missing(GROUP, true) == 0, "it has to be read first");
        check(!themes.fetch(55) && themes.look(GROUP, false, false) == null, "no answer changes nothing");
        kept.single.put(55L, listed(55, "ours", BLUE));
        check(themes.fetch(55) && themes.look(GROUP, false, false).accent == BLUE, "worn once read");
        check(themes.missing(GROUP, false) == 0 && !themes.names().containsKey(55L), "and not offered in the picker");
        kept.onServer = new String[]{ listed(3, "three", RED) };
        check(themes.fetch() && themes.look(GROUP, false, false).accent == BLUE, "a new list leaves it");
        kept.wornOnPhone = new String[]{ listed(55, "ours", BLUE) };
        check(new ChatThemes(kept, kept).look(GROUP, false, false).accent == BLUE, "kept for the next start");
    }

    private static void backgroundPicturesAreKeptAFewAndSpareData() {
        java.io.File directory;
        try {
            directory = java.nio.file.Files.createTempDirectory("theme-art").toFile();
        } catch (java.io.IOException failed) { throw new AssertionError(failed); }
        int[] downloads = { 0 };
        java.util.function.Supplier<byte[]> download = () -> {
            downloads[0]++;
            return new byte[]{ 1, 2, 3 };
        };
        check(ThemeArt.bytes(directory, "a.img", true, download) == null && downloads[0] == 0,
                "sparing the network downloads nothing");
        check(ThemeArt.bytes(directory, "a.img", false, download).length == 3 && downloads[0] == 1, "downloaded");
        check(ThemeArt.bytes(directory, "a.img", true, download).length == 3 && downloads[0] == 1,
                "and drawn from the phone afterwards, sparing or not");
        check(ThemeArt.bytes(directory, "b.img", false, () -> null) == null, "a failed download keeps nothing");
        check(ThemeArt.bytes(directory, "c.img", false, () -> new byte[ThemeArt.LARGEST + 1]) == null,
                "nor does an oversized one");
        for (int i = 0; i < ThemeArt.KEPT + 3; i++) {
            java.io.File[] held = directory.listFiles();
            for (java.io.File file : held) file.setLastModified(file.lastModified() - 10_000);
            ThemeArt.bytes(directory, "n" + i + ".img", false, download);
            check(directory.listFiles().length <= ThemeArt.KEPT, "bounded");
            check(new java.io.File(directory, "n" + i + ".img").isFile(), "the newest stays");
        }
        check(!new java.io.File(directory, "a.img").exists(), "the longest unused goes first");
        check(ThemeArt.name("https://a.example/v/t/pic.png?sig=1").equals(
                ThemeArt.name("https://b.example/v/t/pic.png?sig=2")), "named by path");
        check(!ThemeArt.name("https://a.example/v/t/pic.png").equals(
                ThemeArt.name("https://a.example/v/t/other.png")), "another picture, another name");
        check(!ThemeArt.name("https://a.example/../x").contains("/"), "never a path of its own");
        ThemeArt.clear(directory);
        check(!directory.exists(), "erased at sign-out");
    }

    private static NativeInbox.Message said(String id, String sender, long at, String body, boolean unsent) {
        return new NativeInbox.Message(id, GROUP, sender, body, at, null, null, null, false, -1,
                sender.equals(OWNER) ? null : "Ada", false, NativeInbox.KIND_TEXT, false, unsent, null);
    }

    private static final class Chat {
        final NativeInboxAdapter adapter = new NativeInboxAdapter(new Context(), 1f, m -> {}, p -> {}, m -> {},
                reply -> {});

        Chat(Palette palette, ThemeLook look, NativeInbox.Message... oldestFirst) {
            adapter.palette = palette;
            adapter.showWebThreads(row -> OWNER.equals(row.senderId), OWNER::equals);
            adapter.look(look);
            List<NativeInbox.Message> received = new ArrayList<>(Arrays.asList(oldestFirst));
            Collections.reverse(received);
            adapter.submit(NativeInboxController.Screen.HISTORY, received, null,
                    Collections.<NativeInboxCompose.Pending>emptyList());
        }

        LinearLayout row(int position, LinearLayout recycled) {
            return (LinearLayout) adapter.getView(position, recycled, null);
        }

        LinearLayout row(int position) { return row(position, null); }
    }

    private static TextView body(LinearLayout row) { return (TextView) row.getChildAt(4); }
    private static ThemedBubble bubble(LinearLayout row) { return (ThemedBubble) body(row).getBackground(); }

    private static NativeInbox.Message[] talk() {
        return new NativeInbox.Message[]{ said("1", "ada", 0, "theirs", false), said("2", OWNER, MINUTE, "ours", false),
                said("3", OWNER, 2 * MINUTE, "gone", true), said("4", OWNER, 3 * MINUTE, "🎉", false) };
    }

    private static void aThemedChatsRowsWearIt() {
        ThemeLook look = look(false);
        Chat chat = new Chat(Palette.LIGHT, look, talk());
        LinearLayout theirs = chat.row(0), ours = chat.row(1), unsent = chat.row(2), big = chat.row(3);
        check(bubble(ours).shade() != null && bubble(ours).shade() != bubble(theirs).shade(), "a sheet for each side");
        check(body(ours).getCurrentTextColor() == look.own.ink, "our text reads on our fill");
        check(body(theirs).getCurrentTextColor() == look.other.ink, "their text reads on their fill");
        check(body(ours).getLinkTextColors().colorForTest == look.own.ink, "and so does a link");
        check(body(theirs).getLinkTextColors().colorForTest == look.other.ink, "theirs too");
        check(bubble(unsent).shade() == null, "an unsent message stays an outline");
        check(body(unsent).getCurrentTextColor() == Palette.LIGHT.muted, "in the quiet color");
        check(bubble(big).shade() == null, "large emoji have no bubble");

        // The same view, now showing an unsent message, gives the theme up and its links their color.
        LinearLayout reused = chat.row(2, ours);
        check(reused == ours && bubble(reused).shade() == null, "a recycled row drops the sheet");
        check(body(reused).getLinkTextColors().colorForTest == 0xff0000ee, "and the usual link color returns");

        Chat plain = new Chat(Palette.LIGHT, null, talk());
        LinearLayout untouched = plain.row(1);
        check(bubble(untouched).shade() == null, "no theme, no sheet");
        check(body(untouched).getCurrentTextColor() == Palette.LIGHT.inkOn(Palette.LIGHT.outgoing), "as before");
        check(body(untouched).getLinkTextColors().colorForTest == 0xff0000ee, "links as before");

        ThemeLook oneSided = look(true);
        check(oneSided.other == null, "this variant has no received colors");
        Chat night = new Chat(Palette.DARK, oneSided, talk());
        check(bubble(night.row(0)).shade() == null, "their bubbles are the usual ones");
        check(body(night.row(0)).getCurrentTextColor() == Palette.DARK.ink, "with the usual text");
    }

    private static void rowsLeaveTheirGroundClearOverABackdrop() {
        Chat chat = new Chat(Palette.LIGHT, look(false), talk());
        chat.adapter.backdrop = true;
        LinearLayout row = chat.row(1);
        check(row.getBackgroundColor() == 0, "the backdrop shows through");
        chat.adapter.backdrop = false;
        check(chat.row(1, row).getBackgroundColor() == Palette.LIGHT.background, "without one, the usual ground");
    }

    private static void wordsOnABackdropTakeItsInk() {
        ThemeLook look = look(false);
        check(look.groundInk == 0xffffffff, "white on this blue");
        Chat chat = new Chat(Palette.LIGHT, look, talk());
        chat.adapter.backdrop = true;
        LinearLayout first = chat.row(0), unsent = chat.row(2);
        check(((TextView) first.getChildAt(0)).getCurrentTextColor() == look.groundInk, "the time");
        check(body(unsent).getCurrentTextColor() == look.groundInk, "an unsent message, which has no fill");
        check(body(first).getCurrentTextColor() == look.other.ink, "a bubble's own text does not");
        chat.adapter.look(null);
        chat.adapter.backdrop = false;
        chat.row(0, first);
        check(((TextView) first.getChildAt(0)).getCurrentTextColor() == Palette.LIGHT.subtle, "and the usual ones return");
    }

    /** A list that holds these rows one above the other, moved as a scroll would. */
    private static final class Rows extends ViewGroup {
        Rows() { super(new Context()); }
        @Override protected void onLayout(boolean changed, int l, int t, int r, int b) {}
    }

    private static void scrollingBuildsNothingAndKeepsTheColorsWithTheScreen() {
        Chat chat = new Chat(Palette.LIGHT, look(false), said("1", "ada", 0, "theirs", false),
                said("2", OWNER, MINUTE, "ours", false), said("3", OWNER, 2 * MINUTE, "more", false));
        Rows list = new Rows();
        List<View> bodies = new ArrayList<>();
        for (int position = 0; position < 3; position++) {
            LinearLayout row = chat.row(position);
            list.addView(row);
            View body = row.getChildAt(4);
            row.layout(0, position * 100, 400, position * 100 + 100);
            body.layout(10, 10, 210, 60);
            bubble(row).setBounds(0, 0, 200, 50);
            bodies.add(body);
        }
        Canvas canvas = new Canvas();
        for (View body : bodies) ((ThemedBubble) body.getBackground()).draw(canvas);
        check(canvas.pathsForTest == 3 && canvas.shiftedForTest == -210, "each bubble looks through where it stands: "
                + canvas.shiftedForTest);
        Paint sheet = ((ThemedBubble) bodies.get(1).getBackground()).shade().paint;
        check(((ThemedBubble) bodies.get(2).getBackground()).shade().paint == sheet, "one paint for one side");
        check(sheet.getShader() instanceof LinearGradient, "a gradient");

        int paints = Paint.madeForTest, gradients = LinearGradient.madeForTest, paths = Path.madeForTest,
                built = Path.builtForTest;
        int[] before = new int[3];
        for (int i = 0; i < 3; i++) before[i] = bodies.get(i).getBackground().invalidationsForTest();
        chat.adapter.follow(list);
        for (int i = 0; i < 3; i++) check(bodies.get(i).getBackground().invalidationsForTest() == before[i],
                "a bubble that did not move is left alone");
        for (int frame = 1; frame <= 60; frame++) {
            for (int position = 0; position < 3; position++) {
                list.getChildAt(position).layout(0, position * 100 - frame, 400, position * 100 + 100 - frame);
            }
            chat.adapter.follow(list);
            for (View body : bodies) ((ThemedBubble) body.getBackground()).draw(canvas);
        }
        for (int i = 0; i < 3; i++) check(bodies.get(i).getBackground().invalidationsForTest() == before[i] + 60,
                "each moved bubble is drawn again");
        check(canvas.shiftedForTest == -150, "the sheet stayed with the screen: " + canvas.shiftedForTest);
        check(Paint.madeForTest == paints && LinearGradient.madeForTest == gradients, "no paint or shader per frame");
        check(Path.madeForTest == paths && Path.builtForTest == built, "no path made or rebuilt per frame");
        check(sheet.getShader() instanceof LinearGradient, "still the same sheet");

        // The same colors at the same height build nothing, however often a row is bound.
        chat.adapter.look(look(false));
        check(LinearGradient.madeForTest == gradients, "opening the same theme again builds nothing");
    }

    public static void main(String[] args) {
        linesThatDoNotReadAreLeftOut();
        textReadsAtEveryPointOfEveryGradientUsed();
        aGradientNothingReadsOnIsMovedAsLittleAsItNeeds();
        aBackgroundIsVeiledOnlyUntilTheWordsOnItAreSeen();
        theHeaderAndTheMessageBoxWearTheThemesOwnColors();
        wordsOnABackdropTakeItsInk();
        theListIsKeptAndAFailedAnswerChangesNothing();
        aListKeptWithoutThePartsIsWornAndReadAgain();
        aChatWearsThisPhonesChoiceThenEveryones();
        backgroundPicturesAreKeptAFewAndSpareData();
        aThemedChatsRowsWearIt();
        rowsLeaveTheirGroundClearOverABackdrop();
        scrollingBuildsNothingAndKeepsTheColorsWithTheScreen();
        System.out.println("PASS chat themes: " + assertions + " checks");
    }
}
