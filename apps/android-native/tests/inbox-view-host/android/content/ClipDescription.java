package android.content;

public class ClipDescription {
    public static final String MIMETYPE_TEXT_URILIST = "text/uri-list";
    private final String[] types;
    public int getMimeTypeCount() { return types.length; }
    public String getMimeType(int at) { return types[at]; }
    public ClipDescription(CharSequence label, String[] types) { this.types = types; }
    public boolean hasMimeType(String wanted) {
        for (String type : types) {
            if (wanted.equals(type) || wanted.endsWith("/*") && type.startsWith(wanted.substring(0, wanted.length() - 1)))
                return true;
        }
        return false;
    }
}
