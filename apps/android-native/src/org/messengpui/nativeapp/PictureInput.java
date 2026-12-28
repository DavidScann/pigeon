package org.messengpui.nativeapp;

import android.content.ClipData;
import android.content.ClipDescription;
import android.content.ClipboardManager;
import android.content.Context;
import android.net.Uri;
import android.os.Bundle;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputConnectionWrapper;
import android.view.inputmethod.InputContentInfo;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/**
 * Pictures handed to the text box by a keyboard, and files by the clipboard. Text is left to the box. Every call used here
 * is in API 25, below this app's minimum.
 */
final class PictureInput {
    /** What a keyboard is told it may offer: the picture types the send path takes. */
    private static final String[] TYPES = {"image/jpeg", "image/png", "image/webp", "image/gif"};

    interface Receiver {
        /** True when taken: {@code release} then runs once the pictures have been read. */
        boolean take(List<Uri> pictures, Runnable release);
    }

    private PictureInput() {}

    /** The box's connection to the keyboard, which also takes a picture. */
    static InputConnection connection(InputConnection box, EditorInfo info, Receiver receiver) {
        if (box == null) return null;
        info.contentMimeTypes = TYPES.clone();
        return new InputConnectionWrapper(box, false) {
            @Override public boolean commitContent(InputContentInfo content, int flags, Bundle options) {
                if (!offered(content.getDescription())) return false;
                boolean granted = (flags & InputConnection.INPUT_CONTENT_GRANT_READ_URI_PERMISSION) != 0;
                if (granted) {
                    try { content.requestPermission(); }
                    catch (RuntimeException refused) { return false; }
                }
                // Holding the object holds the permission, so it is given back only after the copy.
                Runnable release = () -> {
                    if (!granted) return;
                    try { content.releasePermission(); }
                    catch (RuntimeException gone) { /* Already given back. */ }
                };
                if (receiver.take(Collections.singletonList(content.getContentUri()), release)) return true;
                release.run();
                return false;
            }
        };
    }

    private static boolean offered(ClipDescription description) {
        for (String type : TYPES) if (description.hasMimeType(type)) return true;
        return false;
    }

    /** Files on the clipboard. */
    static final class Pasted {
        final List<Uri> files;
        /** The clipboard calls them pictures. */
        final boolean pictures;

        private Pasted(List<Uri> files, boolean pictures) { this.files = files; this.pictures = pictures; }
    }

    /**
     * The files on the clipboard, or null when a paste is the box's own business. A clip that has words, such as
     * a picture copied with its web page, is pasted as text.
     */
    static Pasted pasted(Context context) {
        ClipboardManager clipboard = (ClipboardManager) context.getSystemService(Context.CLIPBOARD_SERVICE);
        ClipData clip = clipboard == null ? null : clipboard.getPrimaryClip();
        if (clip == null) return null;
        List<Uri> files = new ArrayList<>();
        for (int i = 0; i < clip.getItemCount(); i++) {
            ClipData.Item item = clip.getItemAt(i);
            if (item.getText() != null || item.getHtmlText() != null) return null;
            Uri uri = item.getUri();
            // A web address is a link to type.
            if (uri != null && "content".equals(uri.getScheme())) files.add(uri);
        }
        ClipDescription said = clip.getDescription();
        boolean pictures = said.getMimeTypeCount() > 0;
        for (int i = 0; i < said.getMimeTypeCount(); i++) {
            String type = said.getMimeType(i);
            // Android adds this one to whatever an address holds.
            if (!ClipDescription.MIMETYPE_TEXT_URILIST.equals(type)) pictures &= type.startsWith("image/");
            else if (said.getMimeTypeCount() == 1) pictures = false;
        }
        return files.isEmpty() ? null : new Pasted(files, pictures);
    }
}
