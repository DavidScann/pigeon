package android.content;

public class Context {
    private final android.content.res.Resources resources = new android.content.res.Resources();
    public android.content.res.Resources getResources() { return resources; }
    public static final String INPUT_METHOD_SERVICE = "input_method";
    public Object getSystemService(String name) { return null; }
}
