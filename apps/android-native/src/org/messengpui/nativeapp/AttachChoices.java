package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;

/**
 * What the attachment sheet of a chat offers, and what each choice asks the system picker for. No Android types.
 *
 * <p>Labels are the reference app's own, except "Sticker file", which it has no words for. A limit is said in a few
 * words, or not at all; the limits themselves are enforced where a picked file is read, not here.
 */
final class AttachChoices {
    /** How many files go at once. */
    static final int MOST = 10;

    enum Kind { CAMERA, PHOTOS, FILES, STICKERS, STICKER_FILE, TAKE_PHOTO, RECORD_VIDEO, CONTACT, LOCATION }

    static final class Choice {
        final Kind kind;
        final String label, note;

        Choice(Kind kind, String label, String note) {
            this.kind = kind;
            this.label = label;
            this.note = note;
        }
    }

    /** The most that is sent from memory. A larger file goes from disk, and a larger picture is made smaller. */
    private static final String SMALL = (AttachmentInput.LIMIT >> 20) + " MB";

    private AttachChoices() {}

    private static String most(boolean encrypted) { return LargeAttachment.limit(encrypted) / 1_000_000 + " MB"; }

    private static String several(boolean encrypted) {
        return "Up to " + MOST + " at once, " + most(encrypted) + " each";
    }

    static String heading(boolean encrypted) {
        return encrypted ? "Attach to encrypted chat" : "Attach without end-to-end encryption";
    }

    /** The sheet for one chat. The camera row is there only when some app can take a photo or a video. */
    static List<Choice> of(boolean encrypted, boolean photoCamera, boolean videoCamera) {
        List<Choice> choices = new ArrayList<>();
        if (photoCamera || videoCamera) choices.add(new Choice(Kind.CAMERA, "Camera", ""));
        choices.add(new Choice(Kind.PHOTOS, "Photos & videos", several(encrypted)));
        choices.add(new Choice(Kind.FILES, "Files", several(encrypted)));
        // A chat without end-to-end encryption is never offered a sticker from an encrypted chat.
        choices.add(new Choice(Kind.STICKERS, "Stickers", "Recent and favorites"));
        choices.add(new Choice(Kind.STICKER_FILE, "Sticker file", "WebP, up to " + SMALL));
        // Only the encrypted form of a shared place is known, so plain chats are not offered it.
        if (encrypted) choices.add(new Choice(Kind.LOCATION, "Location", ""));
        // There is no encrypted form of the card.
        if (!encrypted) choices.add(new Choice(Kind.CONTACT, "Share contact", ""));
        return choices;
    }

    /** The two things a camera row can mean. */
    static List<Choice> camera(boolean encrypted, boolean photoCamera, boolean videoCamera) {
        List<Choice> choices = new ArrayList<>();
        if (photoCamera) choices.add(new Choice(Kind.TAKE_PHOTO, "Take photo", ""));
        if (videoCamera) choices.add(new Choice(Kind.RECORD_VIDEO, "Record video", ""));
        return choices;
    }

    /** The type the system file picker is asked for, or null for a choice that opens no file picker. */
    static String pickerType(Kind kind) {
        switch (kind) {
            case PHOTOS:
            case FILES: return "*/*";
            case STICKER_FILE: return "image/webp";
            default: return null;
        }
    }

    /** Whether the picker lets several files be chosen. */
    static boolean multiple(Kind kind) { return kind == Kind.PHOTOS || kind == Kind.FILES; }

    /**
     * Whether Android has its own photo picker, which needs no permission: Android 13, or Android 11 and 12
     * with the system update that carries it.
     *
     * @param extension the Android R extension version, 0 below Android 11
     */
    static boolean photoPicker(int sdk, int extension) { return sdk >= 33 || sdk >= 30 && extension >= 2; }

    /** What "Photos &amp; videos" takes. A video in another container than MP4 is converted before it is sent. */
    static boolean photo(String mime) {
        return mime != null && (mime.startsWith("image/") || mime.startsWith("video/"));
    }

    /** Narrows {@code *}{@code /*} to photos and videos in one picker, or null. */
    static String[] pickerTypes(Kind kind) {
        return kind == Kind.PHOTOS ? new String[]{"image/*", "video/*"} : null;
    }
}
