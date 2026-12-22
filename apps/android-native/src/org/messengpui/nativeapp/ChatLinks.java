package org.messengpui.nativeapp;

import android.content.ActivityNotFoundException;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.text.Layout;
import android.text.Spannable;
import android.text.SpannableString;
import android.text.Spanned;
import android.text.TextPaint;
import android.text.style.ClickableSpan;
import android.text.style.URLSpan;
import android.text.util.Linkify;
import android.view.View;
import android.widget.TextView;
import android.widget.Toast;

/** Web and mail addresses in message text. Nothing is fetched: a tap hands the address to another app. */
final class ChatLinks {
    private ChatLinks() {}

    /** Whether text can hold an address at all. Most messages cannot, and skip the pattern search while scrolling. */
    static boolean possible(String text) {
        for (int i = 1; i + 1 < text.length(); i++) {
            char c = text.charAt(i);
            if ((c == '.' || c == '@') && Character.isLetterOrDigit(text.charAt(i - 1))
                    && Character.isLetterOrDigit(text.charAt(i + 1))) return true;
            if (c == ':' && text.startsWith("//", i + 1)) return true;
        }
        return false;
    }

    /** Only these leave the app. A message can hold any scheme, such as one that starts another app. */
    static boolean allowed(String url) {
        String value = url == null ? "" : url.trim().toLowerCase(java.util.Locale.ROOT);
        return value.startsWith("http://") || value.startsWith("https://") || value.startsWith("mailto:");
    }

    /** The web addresses in a text, in reading order and once each, as chat text marks them. Any thread. */
    static java.util.List<String> web(String text) {
        java.util.List<String> found = new java.util.ArrayList<>();
        if (text == null || !possible(text)) return found;
        Spannable marked = new SpannableString(text);
        if (!Linkify.addLinks(marked, Linkify.WEB_URLS)) return found;
        URLSpan[] spans = marked.getSpans(0, marked.length(), URLSpan.class);
        java.util.Arrays.sort(spans, (a, b) -> marked.getSpanStart(a) - marked.getSpanStart(b));
        for (URLSpan span : spans) {
            String url = span.getURL();
            if (allowed(url) && !url.trim().toLowerCase(java.util.Locale.ROOT).startsWith("mailto:")
                    && !found.contains(url)) found.add(url);
        }
        return found;
    }

    /** Hands an allowed address to another app. */
    static void open(Context context, String url) {
        if (!allowed(url)) return;
        Uri uri = Uri.parse(url);
        Intent open = "mailto".equals(uri.getScheme()) ? new Intent(Intent.ACTION_SENDTO, uri)
                : new Intent(Intent.ACTION_VIEW, uri.normalizeScheme()).addCategory(Intent.CATEGORY_BROWSABLE);
        try { context.startActivity(open); }
        catch (ActivityNotFoundException | SecurityException unavailable) {
            Toast.makeText(context, "No app can open this link", Toast.LENGTH_SHORT).show();
        }
    }

    static CharSequence mark(String text) {
        if (!possible(text)) return text;
        Spannable marked = new SpannableString(text);
        if (!Linkify.addLinks(marked, Linkify.WEB_URLS | Linkify.EMAIL_ADDRESSES)) return text;
        for (URLSpan found : marked.getSpans(0, marked.length(), URLSpan.class)) {
            int start = marked.getSpanStart(found), end = marked.getSpanEnd(found);
            marked.removeSpan(found);
            if (allowed(found.getURL())) marked.setSpan(new Link(found.getURL()), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        }
        return marked;
    }

    /** Opens the address under a point of the view, if there is one. */
    static boolean openAt(TextView view, float x, float y) {
        CharSequence text = view.getText();
        Layout layout = view.getLayout();
        if (!(text instanceof Spanned) || layout == null) return false;
        int line = layout.getLineForVertical(Math.round(y) - view.getTotalPaddingTop() + view.getScrollY());
        float across = x - view.getTotalPaddingLeft() + view.getScrollX();
        // Beyond the end of a line is not the last word of it.
        if (across < layout.getLineLeft(line) || across > layout.getLineRight(line)) return false;
        int offset = layout.getOffsetForHorizontal(line, across);
        Link[] links = ((Spanned) text).getSpans(offset, offset, Link.class);
        if (links.length == 0) return false;
        links[0].onClick(view);
        return true;
    }

    private static final class Link extends ClickableSpan {
        private final String url;

        Link(String url) { this.url = url; }

        @Override public void updateDrawState(TextPaint paint) { paint.setUnderlineText(true); }

        @Override public void onClick(View view) { open(view.getContext(), url); }
    }
}
