package android.content;

public class ClipData {
    public static class Item {
        private final android.net.Uri uri;
        public Item(android.net.Uri uri) { this.uri = uri; }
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
