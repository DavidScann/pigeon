package android.content;

public class ClipData {
    public static class Item {
        private final android.net.Uri uri;
        private final CharSequence text;
        private final String html;
        public Item(android.net.Uri uri) { this(null, null, null, uri); }
        public Item(CharSequence text, String html, Intent intent, android.net.Uri uri) {
            this.text = text;
            this.html = html;
            this.uri = uri;
        }
        public CharSequence getText() { return text; }
        public String getHtmlText() { return html; }
        public android.net.Uri getUri() { return uri; }
    }
    private final ClipDescription description;
    private final Item[] items;
    public ClipData(ClipDescription description, Item... items) {
        this.description = description;
        this.items = items;
    }
    public ClipDescription getDescription() { return description; }
    public int getItemCount() { return items.length; }
    public Item getItemAt(int at) { return items[at]; }
}
