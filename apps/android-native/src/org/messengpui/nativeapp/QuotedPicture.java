package org.messengpui.nativeapp;

import android.content.Context;
import android.view.View;
import android.widget.LinearLayout;

/** The photo, video or sticker a reply answers, small and behind the reply. Made for the first such reply of a row. */
final class QuotedPicture extends NativeInboxAdapter.PreviewImage {
    /** Implementation choice: small beside a photo of its own, and large enough to tell one from another. */
    static final int WIDTH_DP = 120, HEIGHT_DP = 120;

    QuotedPicture(Context context) {
        super(context);
        // Fainter than a photo of its own, as in Messenger.
        setAlpha(0.6f);
    }

    @Override public CharSequence getAccessibilityClassName() {
        return isClickable() ? "android.widget.Button" : super.getAccessibilityClassName();
    }

    /**
     * What to load the picture by, or null where there is none to show. {@code known} is the original where the
     * chat has it at hand. One further up is told by its excerpt, which starts with what kind it is.
     */
    static NativeInbox.Message original(NativeInboxCompose.Reply reply, NativeInbox.Message known, String thread) {
        if (reply == null || reply.id.isEmpty() || thread == null) return null;
        if (known != null) return known.unsent || !pictured(known.kind) ? null : known;
        for (int kind : new int[] {NativeInbox.KIND_IMAGE, NativeInbox.KIND_VIDEO, NativeInbox.KIND_STICKER}) {
            String label = NativeInbox.Message.placeholder(kind);
            if (reply.excerpt.equals(label) || reply.excerpt.startsWith(label + "\n"))
                return new NativeInbox.Message(reply.id, thread, reply.sender, "", 0, kind);
        }
        return null;
    }

    private static boolean pictured(int kind) {
        return kind == NativeInbox.KIND_IMAGE || kind == NativeInbox.KIND_VIDEO || kind == NativeInbox.KIND_STICKER;
    }

    /**
     * Shows the picture in place of {@code words}, or the words again.
     *
     * @param now the row's own, or null while it has none
     * @return the row's own from now on
     */
    static QuotedPicture show(QuotedPicture now, LinearLayout row, View words, NativeInboxView.Features features,
            NativeInbox.Message original) {
        if (original == null || features == null) {
            if (now != null) now.hide();
            return now;
        }
        QuotedPicture picture = now;
        if (picture == null) {
            picture = new QuotedPicture(row.getContext());
            LinearLayout.LayoutParams behind = new LinearLayout.LayoutParams(-2, -2);
            behind.bottomMargin = -ScreenParts.dp(row.getContext(), 8);
            row.addView(picture, row.indexOfChild(words) + 1, behind);
        }
        QuotedPicture shown = picture;
        // The words come back when it cannot be loaded.
        shown.otherwise(() -> {
            shown.hide();
            words.setVisibility(View.VISIBLE);
        });
        if (features.preview(shown, original, ScreenParts.dp(row.getContext(), WIDTH_DP), features.mediaStamp(original))) {
            words.setVisibility(View.GONE);
            shown.setVisibility(View.VISIBLE);
        } else shown.hide();
        return shown;
    }

    void hide() {
        otherwise(null);
        setTag(null);
        setImageDrawable(null);
        setVisibility(GONE);
    }
}
