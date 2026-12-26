package android.content.res;

public class Resources {
    public int getIdentifier(String name, String type, String from) { return 0; }
    private final android.util.DisplayMetrics metrics = new android.util.DisplayMetrics();
    public android.util.DisplayMetrics getDisplayMetrics() { return metrics; }
    public Configuration getConfiguration() { return Configuration.current; }
    public class Theme {
        public boolean resolveAttribute(int attribute, android.util.TypedValue value, boolean resolveRefs) {
            value.resourceId = 1;
            return true;
        }
    }
}
