package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;

/**
 * What the attachment sheet of a chat offers, and what each choice asks the system picker for. No Android types.
 *
 * <p>Labels are the reference app's own, except "Sticker file", which it has no words for. Each limit is said under
 * the choice it applies to; the limits themselves are enforced where a picked file is read, not here.
 */
final class AttachChoices {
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
        return "Up to " + FileBatch.LIMIT + " at once, " + most(encrypted) + " each. Photos over " + SMALL
                + " and larger videos are made smaller";
    }

    static String heading(boolean encrypted) {
        return encrypted ? "Attach to encrypted chat" : "Attach without end-to-end encryption";
    }

    /** The sheet for one chat. The camera row is there only when some app can take a photo or a video. */
    static List<Choice> of(boolean encrypted, boolean photoCamera, boolean videoCamera) {
        List<Choice> choices = new ArrayList<>();
        if (photoCamera || videoCamera) choices.add(new Choice(Kind.CAMERA, "Camera", taken(photoCamera, videoCamera, encrypted)));
        choices.add(new Choice(Kind.PHOTOS, "Photos & videos",
                (encrypted ? "A GIF up to " + SMALL + " is sent as a short video. " : "") + "Videos are sent as MP4. "
                        + several(encrypted)));
        choices.add(new Choice(Kind.FILES, "Files", several(encrypted)));
        // A chat without end-to-end encryption is never offered a sticker from an encrypted chat.
        choices.add(new Choice(Kind.STICKERS, "Stickers", encrypted ? "Recent and favorites"
                : "Recent and favorites from chats without end-to-end encryption"));
        choices.add(new Choice(Kind.STICKER_FILE, "Sticker file", "WebP images only. Up to " + SMALL));
        // Only the encrypted form of a shared place is known, so plain chats are not offered it.
        if (encrypted) choices.add(new Choice(Kind.LOCATION, "Location", "Where you are now. You see it before it is sent"));
        // There is no encrypted form of the card.
        if (!encrypted) choices.add(new Choice(Kind.CONTACT, "Share contact", "A person saved on this phone"));
        return choices;
    }

    private static String taken(boolean photo, boolean video, boolean encrypted) {
        if (!photo) return "Videos over " + most(encrypted) + " are made smaller";
        return (video ? "Photos and videos" : "Photos") + " up to " + most(encrypted) + "; photos over " + SMALL
                + (video ? " and larger videos" : "") + " are made smaller";
    }

    /** The two things a camera row can mean. */
    static List<Choice> camera(boolean encrypted, boolean photoCamera, boolean videoCamera) {
        List<Choice> choices = new ArrayList<>();
        if (photoCamera) choices.add(new Choice(Kind.TAKE_PHOTO, "Take photo", taken(true, false, encrypted)));
        if (videoCamera) choices.add(new Choice(Kind.RECORD_VIDEO, "Record video", "MP4. " + taken(false, true, encrypted)));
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
