package android.content;

public class Context {
    private final android.content.res.Resources resources = new android.content.res.Resources();
    public android.content.res.Resources getResources() { return resources; }
    public static final String INPUT_METHOD_SERVICE = "input_method";
    public static final String ACCESSIBILITY_SERVICE = "accessibility";
    /** The screen reader a test switches on. */
    public static Object readerForTest;
    public static final String CLIPBOARD_SERVICE = "clipboard";
    /** The clipboard a test fills. */
    public static Object clipboardForTest;
    public Object getSystemService(String name) {
        return ACCESSIBILITY_SERVICE.equals(name) ? readerForTest
                : CLIPBOARD_SERVICE.equals(name) ? clipboardForTest : null;
    }
    public final <T> T getSystemService(Class<T> type) { return null; }
    public static final int MODE_PRIVATE = 0;
    /** Preference files by name, for every context of a test. */
    public static final java.util.Map<String, java.util.Map<String, String>> preferencesForTest = new java.util.HashMap<>();
    public android.content.SharedPreferences getSharedPreferences(String name, int mode) {
        final java.util.Map<String, String> file =
                preferencesForTest.computeIfAbsent(name, key -> new java.util.HashMap<>());
        return (android.content.SharedPreferences) java.lang.reflect.Proxy.newProxyInstance(
                Context.class.getClassLoader(), new Class<?>[] {android.content.SharedPreferences.class},
                (self, method, args) -> {
            if ("getString".equals(method.getName()))
                return file.containsKey(args[0]) ? file.get(args[0]) : (String) args[1];
            if ("getInt".equals(method.getName())) return file.containsKey(args[0]) ? Integer.valueOf(file.get(args[0])) : args[1];
            if (!"edit".equals(method.getName())) throw new UnsupportedOperationException(method.getName());
            return java.lang.reflect.Proxy.newProxyInstance(Context.class.getClassLoader(),
                    new Class<?>[] {android.content.SharedPreferences.Editor.class}, (editor, call, values) -> {
                if (!"putString".equals(call.getName())) return null;
                file.put((String) values[0], (String) values[1]);
                return editor;
            });
        });
    }
    public Context getApplicationContext() { return this; }
    public String getPackageName() { return "org.messengpui.nativeapp"; }
    private final android.content.res.Resources.Theme theme = resources.new Theme();
    public android.content.res.Resources.Theme getTheme() { return theme; }
}
