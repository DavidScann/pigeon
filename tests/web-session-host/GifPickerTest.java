package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;

/**
 * The GIF search's rules: what its lines say, what a file is by its own header, and how a picked GIF goes out.
 * Made-up words and bytes only.
 */
public final class GifPickerTest {
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    private static byte[] gif() {
        return new byte[]{'G', 'I', 'F', '8', '9', 'a', 2, 0, 2, 0, 0, 0, 0, 0x3b};
    }

    private static byte[] mp4() {
        return new byte[]{0, 0, 0, 0x18, 'f', 't', 'y', 'p', 'm', 'p', '4', '2', 0, 0};
    }

    private static boolean wiped(byte[] bytes) {
        for (byte b : bytes) if (b != 0) return false;
        return true;
    }

    private static void linesSayLittle() {
        check("Cat loaf".equals(GifPicker.label("  Cat loaf ")), "a title is the label");
        check("GIF".equals(GifPicker.label("")) && "GIF".equals(GifPicker.label("  \n")) && "GIF".equals(GifPicker.label(null)),
                "no title, no more than GIF");
        check("Cat loaf".equals(GifPicker.label("200x100\tCat loaf")) && "GIF".equals(GifPicker.label("200x100\t")),
                "a listed size is not read out");
        check(GifPicker.shape("200x100\tCat") == .5f && GifPicker.shape("200x300\t") == 1.5f, "as tall as it is");
        check(GifPicker.shape("10x900\t") == 2 && GifPicker.shape("900x10\t") == .5f, "within bounds");
        for (String odd : new String[]{null, "", "Cat", "0x0\tCat", "axb\tCat", "x\t", "tax\tCat x"})
            check(GifPicker.shape(odd) == 1, "square when no size is named: " + odd);
        check("Search GIPHY".equals(GifPicker.HINT) && "Powered by GIPHY".equals(GifPicker.ATTRIBUTION)
                && "No GIFs found".equals(GifPicker.NO_RESULTS) && GifPicker.COLUMNS == 2, "the words and the two columns");

        check(GifPicker.status(false, false, true, false).equals("No GIFs found"), "words with no match");
        check(GifPicker.status(false, true, true, false).equals(GifPicker.FAILED), "words that failed say so quietly");
        check(GifPicker.status(true, false, false, false).equals(GifPicker.BUSY), "words on their way");
        check(GifPicker.status(false, false, false, false).isEmpty(), "a list needs no line");
        // The trending list is nothing the person asked for: if it cannot be read, nothing is said.
        check(GifPicker.status(false, true, true, true).isEmpty() && GifPicker.status(true, false, false, true).isEmpty()
                && GifPicker.status(false, false, true, true).isEmpty(), "no line for the trending list");

        check(GifPicker.trending("") && GifPicker.trending("  ") && GifPicker.trending(null) && !GifPicker.trending("cat"),
                "blank words are the trending list");
        check(GifPicker.waits(true, false, false) && !GifPicker.waits(true, false, true) && !GifPicker.waits(false, false, false)
                && !GifPicker.waits(true, true, false), "previews wait for a tap while the network is spared, as stickers do");
    }

    private static void filesAreWhatTheirHeaderSays() {
        check("image/gif".equals(GifPicker.mime(gif())) && "video/mp4".equals(GifPicker.mime(mp4())), "a GIF and an MP4");
        byte[] old = gif();
        old[4] = '7';
        check("image/gif".equals(GifPicker.mime(old)), "the older GIF header too");
        old[4] = '5';
        check(GifPicker.mime(old) == null, "no other GIF version");
        for (byte[] other : new byte[][]{null, {}, "GIF89a".getBytes(), "<html>not a gif at all</html>".getBytes(),
                {'R', 'I', 'F', 'F', 0, 0, 0, 0, 'W', 'E', 'B', 'P', 0}, {(byte) 0x89, 'P', 'N', 'G', 13, 10, 26, 10, 0, 0, 0, 13}}) {
            check(GifPicker.mime(other) == null, "not sent as a GIF");
        }
        check("giphy.gif".equals(GifPicker.fileName("image/gif")) && "giphy.mp4".equals(GifPicker.fileName("video/mp4")),
                "names say where they came from");
        check(GifPicker.prefersVideo(true) && !GifPicker.prefersVideo(false), "encrypted chats prefer a video");
    }

    /** Stands in for the files worker and the screen: what the file made and what was handed over. */
    private static final class Route {
        final List<String> asked = new ArrayList<>();
        final List<String> shaped = new ArrayList<>();
        final List<NativeSendFlow.File> handed = new ArrayList<>();
        byte[] download;
        boolean throwing, accept = true, convert;
        byte[] raw;

        GifPicker.Prepared prepare(boolean encrypted) {
            return GifPicker.prepare(encrypted, preferVideo -> {
                asked.add("prefer video " + preferVideo);
                raw = download;
                return download;
            }, (bytes, mime, name, encrypting) -> {
                shaped.add(mime + " " + name + " " + encrypting);
                if (throwing) throw new IllegalStateException();
                if (convert) return new NativeSendFlow.File(name, "video/mp4", new byte[]{9, 9}, false, true, 2, 2, new byte[]{5});
                return new NativeSendFlow.File(name, mime, bytes, false, 2, 2, new byte[]{5});
            });
        }

        GifPicker.Outcome submit(GifPicker.Prepared made) {
            return GifPicker.submit(made, file -> {
                handed.add(file);
                return accept;
            });
        }
    }

    private static void aPlainChatGetsTheGifAsItIs() {
        Route route = new Route();
        route.download = gif();
        GifPicker.Prepared made = route.prepare(false);
        check(route.asked.equals(List.of("prefer video false")), "a plain chat asks for a GIF");
        check(route.shaped.equals(List.of("image/gif giphy.gif false")), "shaped as a GIF, not as an encrypted chat's file");
        check(made.file != null && made.file.bytes == route.raw && !wiped(made.file.bytes), "its own bytes, kept until handed over");
        check(route.submit(made) == GifPicker.Outcome.QUEUED && route.handed.size() == 1
                && route.handed.get(0) == made.file, "handed to the composer once");
        check(wiped(made.file.bytes) && wiped(made.file.thumbnail), "and wiped once it is");
    }

    private static void anEncryptedChatGetsAVideoThatPlaysAsAGif() {
        Route route = new Route();
        route.download = mp4();
        GifPicker.Prepared made = route.prepare(true);
        check(route.asked.equals(List.of("prefer video true")), "an encrypted chat asks for a video");
        check(route.shaped.equals(List.of("video/mp4 giphy.mp4 true")), "shaped for the encrypted route");

        // A GIF that had to be converted leaves its own bytes behind, and they are wiped.
        route = new Route();
        route.download = gif();
        route.convert = true;
        made = route.prepare(true);
        check(made.file != null && made.file.gif && wiped(route.raw), "the converted GIF's source is wiped at once");
        check(route.submit(made) == GifPicker.Outcome.QUEUED && wiped(made.file.bytes), "and the result when handed over");
    }

    private static void nothingGoesOutWhenAnythingFails() {
        Route route = new Route();
        GifPicker.Prepared made = route.prepare(false);
        check(made.file == null && route.shaped.isEmpty() && route.submit(made) == GifPicker.Outcome.NO_FILE
                && route.handed.isEmpty(), "no download (sending off, an unknown GIF), no send");
        route.download = new byte[0];
        check(route.prepare(false).refused == GifPicker.Outcome.NO_FILE, "an empty download is none");

        route = new Route();
        route.download = "<html>an error page</html>".getBytes();
        made = route.prepare(true);
        check(made.refused == GifPicker.Outcome.UNREADABLE && route.shaped.isEmpty() && wiped(route.raw)
                && route.submit(made) == GifPicker.Outcome.UNREADABLE && route.handed.isEmpty(),
                "a file that is no GIF or video is never shaped, sent or kept");

        route = new Route();
        route.download = gif();
        route.throwing = true;
        made = route.prepare(true);
        check(made.refused == GifPicker.Outcome.NOT_SHAPED && wiped(route.raw) && route.submit(made) == GifPicker.Outcome.NOT_SHAPED
                && route.handed.isEmpty(), "a file that cannot be made is wiped and not sent");

        route = new Route();
        route.download = gif();
        route.accept = false;
        made = route.prepare(false);
        check(route.submit(made) == GifPicker.Outcome.REFUSED && route.handed.size() == 1 && wiped(made.file.bytes),
                "a composer that refuses (the chat changed, sending went off) gets the file once and it is wiped");

        // Failing to find the native library or running out of memory is an outcome, not a crash.
        GifPicker.Prepared lost = GifPicker.prepare(false, prefer -> { throw new UnsatisfiedLinkError(); }, null);
        check(lost.refused == GifPicker.Outcome.NOT_SHAPED && lost.file == null, "a missing library is not a crash");
    }

    private static void theLogHoldsCountsAndOutcomesOnly() {
        check("search kind=words results=12 outcome=ok".equals(GifPicker.searchLine(false, 12, false, "")), "a search");
        check("search kind=trending results=0 outcome=failed why=status_4xx".equals(GifPicker.searchLine(true, 0, true, "status 4xx")),
                "a failed one says its kind");
        String hostile = GifPicker.searchLine(false, 0, true, "cat\nhttps://i.giphy.com/x.gif?secret=1 " + "x".repeat(200));
        check(!hostile.contains("\n") && !hostile.contains("/") && !hostile.contains("=1") && hostile.length() < 120,
                "nothing but letters and digits of a kind is logged, and not much of it");
        check("send route=plain outcome=queued".equals(GifPicker.sendLine(false, GifPicker.Outcome.QUEUED)), "a send");
        check("send route=encrypted outcome=no_file".equals(GifPicker.sendLine(true, GifPicker.Outcome.NO_FILE)), "a refused one");
        check("closed previews=7 unavailable=1 dataSaver=false".equals(GifPicker.closeLine(7, 1, false)), "the close");
        check("MessengerGifs".equals(GifPicker.LOG_TAG), "the tag");
    }

    public static void main(String[] args) {
        linesSayLittle();
        filesAreWhatTheirHeaderSays();
        aPlainChatGetsTheGifAsItIs();
        anEncryptedChatGetsAVideoThatPlaysAsAGif();
        nothingGoesOutWhenAnythingFails();
        theLogHoldsCountsAndOutcomesOnly();
        System.out.println("GifPickerTest: " + assertions + " checks");
    }
}
