package org.messengpui.nativeapp;

import android.content.ActivityNotFoundException;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.provider.ContactsContract;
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

/**
 * Web and mail addresses and phone numbers in message text. Nothing is fetched or looked up: a tap hands the
 * address to another app, or the number to the dialler, which does not call it by itself.
 */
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

    /** A longer text is not searched for numbers: the search costs time in proportion to it. */
    static final int PHONE_TEXT = 2000;
    private static final int PHONE_DIGITS = 7;

    /** Whether text holds enough digits close together to be a phone number. */
    static boolean phoneable(String text) {
        if (text.length() > PHONE_TEXT) return false;
        for (int i = 0, digits = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            if (Character.isDigit(c)) {
                if (++digits >= PHONE_DIGITS) return true;
            } else if (c != ' ' && c != '\u00a0' && c != '-' && c != '.' && c != '(' && c != ')' && c != '/') {
                digits = 0;
            }
        }
        return false;
    }

    /** Whether the digits stand by themselves, and are no part of a file name, a code or an address. */
    static boolean alone(String text, int start, int end) {
        if (start > 0) {
            char before = text.charAt(start - 1);
            if (Character.isLetterOrDigit(before) || "_-./@#=".indexOf(before) >= 0) return false;
        }
        if (end >= text.length()) return true;
        char after = text.charAt(end);
        if (Character.isLetterOrDigit(after) || "_@=".indexOf(after) >= 0) return false;
        // A stop ends a sentence, unless more follows at once.
        return "-./".indexOf(after) < 0 || end + 1 == text.length() || !Character.isLetterOrDigit(text.charAt(end + 1));
    }

    /** A plain number and nothing else: no codes with {@code *} or {@code #}, no extensions or parameters. */
    static boolean dialable(String url) {
        if (url == null || !url.startsWith("tel:")) return false;
        int from = url.startsWith("tel:+") ? 5 : 4;
        if (url.length() == from) return false;
        for (int i = from; i < url.length(); i++) {
            if (url.charAt(i) < '0' || url.charAt(i) > '9') return false;
        }
        return true;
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

    /**
     * Hands an allowed address to another app. A group's invite link stays here, where {@link LinkActivity} asks
     * before anything is joined.
     */
    /** A person's page in the Facebook app, or in the browser where there is none. */
    static void openProfile(Context context, String id) {
        String url = PersonPage.profile(id);
        if (url == null) return;
        // Its own address: two parts of the app take the web one, and Android would ask which.
        try {
            context.startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse("fb://profile/" + id))
                    .setPackage("com.facebook.katana"));
            return;
        } catch (ActivityNotFoundException | SecurityException absent) { /* The browser, then. */ }
        open(context, url);
    }

    static void open(Context context, String url) {
        if (!allowed(url)) return;
        IncomingLink link = IncomingLink.parse(url);
        if (link != null && link.join != null) {
            Intent ask = new Intent(context, LinkActivity.class).setAction(Intent.ACTION_VIEW).setData(Uri.parse(url));
            if (!(context instanceof android.app.Activity)) ask.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            context.startActivity(ask);
            return;
        }
        Uri uri = Uri.parse(url);
        Intent open = "mailto".equals(uri.getScheme()) ? new Intent(Intent.ACTION_SENDTO, uri)
                : new Intent(Intent.ACTION_VIEW, uri.normalizeScheme()).addCategory(Intent.CATEGORY_BROWSABLE);
        try { context.startActivity(open); }
        catch (ActivityNotFoundException | SecurityException unavailable) {
            Toast.makeText(context, "No app can open this link", Toast.LENGTH_SHORT).show();
        }
    }

    /** A {@code geo:} address of numbers, as {@link ReadableContent.Place} builds one, and nothing added to it. */
    static boolean mappable(String geoUri) {
        return geoUri != null && geoUri.matches("geo:-?[0-9.]+,-?[0-9.]+\\?q=-?[0-9.]+,-?[0-9.]+");
    }

    /** Hands a shared place to a map app. */
    static void openMap(Context context, String geoUri) {
        if (!mappable(geoUri)) return;
        try { context.startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(geoUri))); }
        catch (ActivityNotFoundException | SecurityException unavailable) {
            Toast.makeText(context, "No app can show this place", Toast.LENGTH_SHORT).show();
        }
    }

    /** Offers the dialler or an email app for one line of a contact card. Nothing is called or sent by itself. */
    static void reach(Context context, ReadableContent.Detail detail) {
        Intent open = detail.email
                ? new Intent(Intent.ACTION_SENDTO, Uri.fromParts("mailto", detail.target(), null))
                : new Intent(Intent.ACTION_DIAL, Uri.fromParts("tel", detail.target(), null));
        start(context, open, detail.email ? "No app can send email" : "No app can call this number");
    }

    /**
     * Opens Android's own new-contact screen filled in. Nothing is written to the phone's contacts until
     * the person saves there, and no permission is asked.
     */
    static void addContact(Context context, ReadableContent.Contact contact) {
        Intent add = new Intent(ContactsContract.Intents.Insert.ACTION)
                .setType(ContactsContract.RawContacts.CONTENT_TYPE);
        for (java.util.Map.Entry<String, String> extra : contact.extras().entrySet())
            add.putExtra(extra.getKey(), extra.getValue());
        start(context, add, "No app can add contacts");
    }

    private static void start(Context context, Intent intent, String missing) {
        try { context.startActivity(intent); }
        catch (ActivityNotFoundException | SecurityException unavailable) {
            Toast.makeText(context, missing, Toast.LENGTH_SHORT).show();
        }
    }

    /** Fills the dialler with a number that {@link #dialable} allows. */
    static void dial(Context context, String url) {
        if (!dialable(url)) return;
        try { context.startActivity(new Intent(Intent.ACTION_DIAL, Uri.parse(url))); }
        catch (ActivityNotFoundException | SecurityException unavailable) {
            Toast.makeText(context, "No app can call this number", Toast.LENGTH_SHORT).show();
        }
    }

    static CharSequence mark(String text) {
        int sought = (possible(text) ? Linkify.WEB_URLS | Linkify.EMAIL_ADDRESSES : 0)
                | (phoneable(text) ? Linkify.PHONE_NUMBERS : 0);
        if (sought == 0) return text;
        Spannable marked = new SpannableString(text);
        if (!Linkify.addLinks(marked, sought)) return text;
        for (URLSpan found : marked.getSpans(0, marked.length(), URLSpan.class)) {
            int start = marked.getSpanStart(found), end = marked.getSpanEnd(found);
            marked.removeSpan(found);
            if (allowed(found.getURL()) || dialable(found.getURL()) && alone(text, start, end))
                marked.setSpan(new Link(found.getURL()), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        }
        return marked;
    }

    /**
     * The text with its street addresses marked too, or null when there is nothing to add. A stretch that is
     * already a link stays what it was.
     */
    static Spannable withAddresses(CharSequence text, java.util.List<int[]> ranges) {
        Spannable marked = new SpannableString(text);
        boolean added = false;
        for (int[] range : ranges) {
            if (range[1] > marked.length() || marked.getSpans(range[0], range[1], Link.class).length > 0) continue;
            String address = marked.subSequence(range[0], range[1]).toString();
            marked.setSpan(new Link(StreetAddresses.geo(address)), range[0], range[1],
                    Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            added = true;
        }
        return added ? marked : null;
    }

    /** Hands an address found in a message to a map app, on a tap. */
    private static void openAddress(Context context, String geo) {
        start(context, new Intent(Intent.ACTION_VIEW, Uri.parse(geo)), "No app can show this place");
    }

    /** Opens the address under a point of the view, if there is one. */
    static boolean openAt(TextView view, float x, float y) {
        Link link = at(view, x, y, Link.class);
        if (link == null) return false;
        link.onClick(view);
        return true;
    }

    /** What is marked under a point of the view, or null. */
    static <T> T at(TextView view, float x, float y, Class<T> kind) {
        CharSequence text = view.getText();
        Layout layout = view.getLayout();
        if (!(text instanceof Spanned) || layout == null) return null;
        int line = layout.getLineForVertical(Math.round(y) - view.getTotalPaddingTop() + view.getScrollY());
        float across = x - view.getTotalPaddingLeft() + view.getScrollX();
        // Beyond the end of a line is not the last word of it.
        if (across < layout.getLineLeft(line) || across > layout.getLineRight(line)) return null;
        int offset = layout.getOffsetForHorizontal(line, across);
        T[] found = ((Spanned) text).getSpans(offset, offset, kind);
        return found.length == 0 ? null : found[0];
    }

    private static final class Link extends ClickableSpan {
        private final String url;

        Link(String url) { this.url = url; }

        @Override public void updateDrawState(TextPaint paint) { paint.setUnderlineText(true); }

        @Override public void onClick(View view) {
            // Only {@link #withAddresses} makes one: a message's own geo: text is never marked.
            if (url.startsWith("geo:0,0?q=")) openAddress(view.getContext(), url);
            else if (dialable(url)) dial(view.getContext(), url);
            else open(view.getContext(), url);
        }
    }
}
