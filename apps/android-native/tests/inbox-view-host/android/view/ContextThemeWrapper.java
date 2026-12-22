package android.view;

/** Host double: remembers the configuration put over the base one. */
public class ContextThemeWrapper extends android.content.Context {
    public android.content.res.Configuration overrideForTest;
    public void applyOverrideConfiguration(android.content.res.Configuration value) { overrideForTest = value; }
}
