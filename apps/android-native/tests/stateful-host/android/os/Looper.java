package android.os;

/** Host-test-only thread identity shim. Never packaged in the production application. */
public final class Looper {
    private static final Looper MAIN=new Looper();
    private Looper() {}
    public static Looper getMainLooper(){return MAIN;}
    private static final ThreadLocal<Looper> CURRENT = new ThreadLocal<>();
    public static Looper myLooper(){return CURRENT.get();}
    public static void setMainForTest(boolean main) {
        if (main) CURRENT.set(MAIN); else CURRENT.remove();
    }
}
