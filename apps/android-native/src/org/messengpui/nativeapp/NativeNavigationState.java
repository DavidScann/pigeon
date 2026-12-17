package org.messengpui.nativeapp;

/** Restorable navigation metadata only; never contains field values or authentication state. */
final class NativeNavigationState {
    static final String LOGIN = "login";
    static final String RECOVERY = "recovery";
    static final String REGISTRATION = "registration";
    static final String NAME = "name";

    final String route;
    final boolean demo;
    final boolean recoveryEmailMode;
    final boolean recoveryFromRegistration;

    private NativeNavigationState(String route, boolean demo, boolean emailMode, boolean fromRegistration) {
        this.route = route;
        this.demo = demo;
        this.recoveryEmailMode = emailMode;
        this.recoveryFromRegistration = fromRegistration;
    }

    static NativeNavigationState restore(String savedRoute, boolean demo, boolean emailMode, boolean fromRegistration) {
        String route = LOGIN;
        if (!demo && (RECOVERY.equals(savedRoute) || REGISTRATION.equals(savedRoute) || NAME.equals(savedRoute))) {
            route = savedRoute;
        }
        return new NativeNavigationState(route, demo, emailMode, RECOVERY.equals(route) && fromRegistration);
    }

    static String recoveryBackRoute(boolean fromRegistration) {
        return fromRegistration ? REGISTRATION : LOGIN;
    }
}
