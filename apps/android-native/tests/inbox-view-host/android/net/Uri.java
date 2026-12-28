package android.net;

public class Uri {
    private final String written;
    private Uri(String written) { this.written = written; }
    public static Uri parse(String written) { return new Uri(written); }
    @Override public String toString() { return written; }
    public String getScheme() { return written.contains(":") ? written.substring(0, written.indexOf(':')) : null; }
}
