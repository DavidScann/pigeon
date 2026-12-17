package org.messengpui.nativeapp;

/** Executes the production route policy without an Android runtime. */
public final class NativeNavigationStateTest {
    private static void check(boolean value, String message) {
        if (!value) throw new AssertionError(message);
    }

    public static void main(String[] args) {
        for (String route : new String[]{"login", "registration", "name", "recovery"}) {
            NativeNavigationState before = NativeNavigationState.restore(route, false, true, true);
            NativeNavigationState after = NativeNavigationState.restore(before.route, before.demo,
                before.recoveryEmailMode, before.recoveryFromRegistration);
            check(route.equals(after.route), route + " survives save/restore");
            check(!after.demo, route + " remains outside demo");
            check(after.recoveryEmailMode, "selected recovery mode survives outside its route");
            check(after.recoveryFromRegistration == "recovery".equals(route), "origin is relevant only to recovery");
        }
        NativeNavigationState loginRecovery = NativeNavigationState.restore("recovery", false, false, false);
        check("login".equals(NativeNavigationState.recoveryBackRoute(loginRecovery.recoveryFromRegistration)),
            "login recovery returns to login");
        NativeNavigationState registrationRecovery = NativeNavigationState.restore("recovery", false, true, true);
        check("registration".equals(NativeNavigationState.recoveryBackRoute(registrationRecovery.recoveryFromRegistration)),
            "registration recovery returns to registration");
        for (String invalid : new String[]{null, "", "NAME", "unknown", "recovery/password", "name\u0000"}) {
            NativeNavigationState restored = NativeNavigationState.restore(invalid, false, false, true);
            check("login".equals(restored.route), "unknown routes fail back to login");
            check(!restored.recoveryFromRegistration, "invalid route cannot retain a registration origin");
        }
        NativeNavigationState demo = NativeNavigationState.restore("recovery", true, true, true);
        check(demo.demo && "login".equals(demo.route) && !demo.recoveryFromRegistration,
            "demo is restored independently of stale authentication navigation");
        NativeNavigationState exitedDemo = NativeNavigationState.restore("login", false, false, false);
        check(!exitedDemo.demo, "saved login is not forced back into demo");
        System.out.println("PASS navigation recreation metadata, route whitelist, recovery mode and Back destinations");
    }
}
