package android.content;

public class ClipDescription {
    private final String[] types;
    public ClipDescription(CharSequence label, String[] types) { this.types = types; }
    public boolean hasMimeType(String wanted) {
        for (String type : types) {
            if (wanted.equals(type) || wanted.endsWith("/*") && type.startsWith(wanted.substring(0, wanted.length() - 1)))
                return true;
        }
        return false;
    }
}
