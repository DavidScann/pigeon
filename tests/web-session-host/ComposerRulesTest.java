package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;
import org.messengpui.nativeapp.ComposerPanelState.Keys;
import org.messengpui.nativeapp.ComposerPanelState.Tab;

/** The composer's decisions: the panel against the keyboard, the folding buttons and the attachment choices. */
public final class ComposerRulesTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    public static void main(String[] args) {
        panel();
        height();
        fold();
        choices();
        System.out.println("ComposerRulesTest ok (" + checks + " checks)");
    }

    private static void panel() {
        final int min = 100, keyboard = 800, target = 800;
        ComposerPanelState s = new ComposerPanelState();
        check(!s.open() && s.height(target, 0) == 0 && s.toKeyboard(false) == Keys.NONE && !s.close(), "starts closed");

        check(s.key(false) == Keys.HIDE && s.open() && s.tab() == Tab.EMOJI, "the key opens emoji and hides the keyboard");
        check(s.height(target, keyboard) == 0, "nothing beside a full keyboard");
        check(s.height(target, 300) == 500, "what the keyboard leaves");
        check(s.height(target, 0) == target && s.height(target, 900) == 0, "all of it, and never less than none");

        check(s.key(false) == Keys.SHOW && s.open() && s.returning(), "the key then asks for the keyboard");
        check(!s.keyboard(0, min) && s.height(target, 0) == target, "the space is held while it comes");
        check(s.keyboard(keyboard, min) && !s.open(), "it arrived and took the space");

        s.show(Tab.STICKERS);
        check(!s.keyboard(keyboard, min) && s.open() && s.tab() == Tab.STICKERS,
                "a keyboard already up does not close a panel just opened");
        check(!s.keyboard(0, min) && !s.keyboard(60, min) && s.open(), "a strip is no keyboard");
        check(s.keyboard(keyboard, min) && !s.open(), "a keyboard raised by the box closes the panel");

        s.keyboard(0, min);
        s.key(false);
        check(s.toKeyboard(false) == Keys.SHOW && s.gaveUp() && !s.open(), "one that never comes is given up on");
        check(!s.gaveUp(), "once");

        s.key(false);
        check(!s.gaveUp() && s.open(), "an open panel that asked for nothing is not given up on");
        check(s.toKeyboard(true) == Keys.SHOW && !s.open(), "with a hardware keyboard it closes at once");

        s.key(false);
        s.toKeyboard(false);
        check(s.key(false) == Keys.HIDE && s.open() && !s.returning(), "pressed again before the keyboard came");
        s.show(Tab.STICKERS);
        check(s.close() && !s.close() && !s.returning(), "back closes it once");
    }

    private static void height() {
        float d = 3;
        check(ComposerPanelState.target(900, 2400, false, d) == 900, "the keyboard's own height");
        check(ComposerPanelState.target(0, 2400, false, d) == 960, "a guess of two fifths, at most 320dp");
        check(ComposerPanelState.target(0, 1800, false, d) == 720, "two fifths of a short screen");
        check(ComposerPanelState.target(0, 1080, true, d) == 540, "half of a screen on its side");
        check(ComposerPanelState.target(200, 2400, false, d) == 660, "never too small to use");
        check(ComposerPanelState.target(2000, 2400, false, d) == 1440, "never more than three fifths");
        check(ComposerPanelState.target(500, 700, true, d) == 420, "a very short screen keeps some chat in view");
    }

    private static void fold() {
        ComposerFold f = new ComposerFold();
        check(!f.folded(false, false, false), "an empty box keeps the buttons");
        check(f.folded(true, false, false), "text folds them");
        check(!f.folded(true, true, false), "not while recording");
        check(!f.folded(true, false, true), "not under the panel");
        f.reopen();
        check(!f.folded(true, false, false), "the arrow brings them back");
        f.typed();
        check(f.folded(true, false, false), "until the text changes");
    }

    private static String labels(List<AttachChoices.Choice> choices) {
        List<String> out = new ArrayList<>();
        for (AttachChoices.Choice choice : choices) out.add(choice.label);
        return String.join(", ", out);
    }

    private static AttachChoices.Choice find(List<AttachChoices.Choice> choices, AttachChoices.Kind kind) {
        for (AttachChoices.Choice choice : choices) if (choice.kind == kind) return choice;
        throw new AssertionError("no " + kind);
    }

    private static void choices() {
        List<AttachChoices.Choice> secret = AttachChoices.of(true, true, true), plain = AttachChoices.of(false, true, true);
        check(labels(secret).equals("Camera, Photos & videos, Files, Stickers, Sticker file, Location"), labels(secret));
        check(labels(plain).equals("Camera, Photos & videos, Files, Stickers, Sticker file, Share contact"),
                "a contact card only without encryption, and no location there");
        check(labels(AttachChoices.of(true, false, false)).equals("Photos & videos, Files, Stickers, Sticker file, Location"),
                "no camera row without a camera app");
        check(AttachChoices.pickerType(AttachChoices.Kind.LOCATION) == null
                && !AttachChoices.multiple(AttachChoices.Kind.LOCATION), "a place opens no file picker");
        check(find(plain, AttachChoices.Kind.CONTACT).note.equals("A person saved on this phone")
                && AttachChoices.pickerType(AttachChoices.Kind.CONTACT) == null, "the card opens no file picker");
        check(AttachChoices.of(true, true, false).size() == 6 && AttachChoices.of(true, false, true).size() == 6,
                "either camera is enough");
        check(labels(AttachChoices.camera(true, true, true)).equals("Take photo, Record video"), "the camera's two uses");
        check(labels(AttachChoices.camera(true, false, true)).equals("Record video"), "only what there is");

        check(find(AttachChoices.camera(false, true, true), AttachChoices.Kind.RECORD_VIDEO).note.equals("MP4. Videos over 25 MB are made smaller")
                && find(AttachChoices.camera(false, true, true), AttachChoices.Kind.TAKE_PHOTO).note.equals("Photos up to 25 MB; photos over 8 MB are made smaller"),
                "a recorded video and a taken photo may be as large as a picked one");
        check(find(AttachChoices.camera(true, true, false), AttachChoices.Kind.TAKE_PHOTO).note.contains("up to 100 MB")
                && find(AttachChoices.of(true, true, true), AttachChoices.Kind.CAMERA).note
                        .startsWith("Photos and videos up to 100 MB; ")
                && find(AttachChoices.of(false, true, false), AttachChoices.Kind.CAMERA).note.startsWith("Photos up to 25 MB; ")
                && find(AttachChoices.of(false, false, true), AttachChoices.Kind.CAMERA).note.equals("Videos over 25 MB are made smaller"),
                "the camera says the chat's limit");

        check(AttachChoices.heading(true).equals("Attach to encrypted chat")
                && AttachChoices.heading(false).equals("Attach without end-to-end encryption"), "each chat says which it is");
        check(find(plain, AttachChoices.Kind.STICKERS).note.contains("without end-to-end encryption")
                && !find(secret, AttachChoices.Kind.STICKERS).note.contains("encryption"),
                "a plain chat says where its stickers come from");
        for (AttachChoices.Choice choice : secret) {
            check(!choice.label.contains("MP4") && !choice.label.contains("WebP"), "no format names in " + choice.label);
            if (choice.kind != AttachChoices.Kind.STICKERS && choice.kind != AttachChoices.Kind.LOCATION)
                check(choice.note.contains("MB"), choice.label + " says its limit");
        }
        for (AttachChoices.Kind kind : new AttachChoices.Kind[] {AttachChoices.Kind.PHOTOS, AttachChoices.Kind.FILES})
            check(find(secret, kind).note.contains("10 at once, 100 MB each")
                    && find(plain, kind).note.contains("10 at once, 25 MB each")
                    && find(plain, kind).note.contains("Photos over 8 MB and larger videos are made smaller"),
                    kind + " says what each may be");
        check(find(secret, AttachChoices.Kind.STICKER_FILE).note.equals("WebP images only. Up to 8 MB"),
                "a sticker file stays small");
        check(find(secret, AttachChoices.Kind.PHOTOS).note.contains("MP4")
                && find(secret, AttachChoices.Kind.STICKER_FILE).note.contains("WebP"), "the types are said where they apply");
        check(find(secret, AttachChoices.Kind.PHOTOS).note.contains("GIF")
                && !find(plain, AttachChoices.Kind.PHOTOS).note.contains("GIF"), "only an encrypted chat turns a GIF into video");

        check("*/*".equals(AttachChoices.pickerType(AttachChoices.Kind.PHOTOS))
                && String.join(" ", AttachChoices.pickerTypes(AttachChoices.Kind.PHOTOS)).equals("image/* video/*"),
                "photos and videos in one picker");
        check("*/*".equals(AttachChoices.pickerType(AttachChoices.Kind.FILES))
                && AttachChoices.pickerTypes(AttachChoices.Kind.FILES) == null, "any file");
        check("image/webp".equals(AttachChoices.pickerType(AttachChoices.Kind.STICKER_FILE))
                && AttachChoices.pickerType(AttachChoices.Kind.CAMERA) == null
                && AttachChoices.pickerType(AttachChoices.Kind.STICKERS) == null, "a sticker file is WebP");

        check(AttachChoices.photoPicker(33, 0) && AttachChoices.photoPicker(35, 0), "Android 13 has the photo picker");
        check(AttachChoices.photoPicker(30, 2) && AttachChoices.photoPicker(32, 7), "so does an updated 11 or 12");
        check(!AttachChoices.photoPicker(30, 1) && !AttachChoices.photoPicker(32, 0)
                && !AttachChoices.photoPicker(29, 9) && !AttachChoices.photoPicker(26, 0), "older ones keep the file picker");
        check(AttachChoices.photo("image/heic") && AttachChoices.photo("video/mp4")
                && AttachChoices.photo("video/quicktime") && AttachChoices.photo("video/webm"), "photos and videos");
        check(!AttachChoices.photo(null) && !AttachChoices.photo("application/pdf")
                && !AttachChoices.photo("audio/mp4"), "and nothing else from the photo picker");
    }
}
