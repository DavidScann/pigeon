package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.app.KeyguardManager;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.hardware.biometrics.BiometricManager;
import android.hardware.biometrics.BiometricPrompt;
import android.os.Build;
import android.os.CancellationSignal;
import android.os.SystemClock;
import android.provider.Settings;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.Window;
import android.view.WindowManager;
import android.widget.LinearLayout;
import android.widget.TextView;

/**
 * One chat screen's side of app lock ({@link AppLock} decides when). The screen passes on its lifecycle.
 *
 * <p>While locked, the screen takes its chat content down ({@code hide}) and builds none, and a cover over it
 * offers Unlock. While the lock is on, the screen is kept out of screenshots and of recent apps. The check is
 * the phone's own: BiometricPrompt from Android 11, the keyguard's screen before that. It hides the screen; it
 * encrypts nothing.
 */
final class LockGate {
    /** Request codes for {@code onActivityResult}, below Android 11. */
    static final int UNLOCK_REQUEST = 76, CONFIRM_REQUEST = 77;
    private static final String ON = "app_lock", AFTER = "app_lock_after";

    private final Activity activity;
    private final Runnable hide, show, back;
    private final LockFlow flow = new LockFlow(new Screen(), AppLock.PROCESS);
    private Dialog cover;
    private TextView line, unlock;
    private CancellationSignal prompt;

    /** @param hide takes chat content and its windows down; {@code show} may build them again */
    LockGate(Activity activity, Runnable hide, Runnable show, Runnable back) {
        this.activity = activity;
        this.hide = hide;
        this.show = show;
        this.back = back;
    }

    private static SharedPreferences preferences(Context context) {
        // The store the screens already read at start, so app lock adds no file to it.
        return context.getSharedPreferences(MessengerSyncService.PREFERENCES, Context.MODE_PRIVATE);
    }

    static boolean on(Context context) { return preferences(context).getBoolean(ON, false); }

    static long after(Context context) {
        return AppLock.delay(preferences(context).getLong(AFTER, AppLock.DEFAULT_DELAY));
    }

    static void save(Context context, boolean on) { preferences(context).edit().putBoolean(ON, on).apply(); }

    static void saveDelay(Context context, long after) { preferences(context).edit().putLong(AFTER, after).apply(); }

    /** Sign-out: the next account starts with app lock off, as it starts with sending off. */
    static void forget(Context context) { preferences(context).edit().remove(ON).remove(AFTER).apply(); }

    /** Whether the phone has a PIN, pattern or password to check against. */
    static boolean screenLock(Context context) {
        KeyguardManager keyguard = context.getSystemService(KeyguardManager.class);
        return keyguard != null && keyguard.isDeviceSecure();
    }

    boolean locked() { return flow.locked(); }

    void start() { flow.start(); }

    void resume() { flow.resume(); }

    void stop() { flow.stop(); }

    void destroy() {
        if (prompt != null) prompt.cancel();
        prompt = null;
        flow.destroy();
    }

    /** The screen started a system screen for a result. */
    void errand() { AppLock.PROCESS.errand(); }

    /** Takes the keyguard's answer to {@link #UNLOCK_REQUEST}. */
    boolean result(int request, int code) {
        if (request != UNLOCK_REQUEST) return false;
        flow.answered(code == Activity.RESULT_OK);
        return true;
    }

    /** Keeps the screen out of screenshots and recent apps while the lock is on. */
    void secure() { secure(on(activity)); }

    private void secure(boolean on) {
        flag(activity.getWindow(), on);
        if (Build.VERSION.SDK_INT >= 33) activity.setRecentsScreenshotEnabled(!on);
    }

    /** The same for a window over the screen: it does not take the flag from the screen under it. */
    static void guard(Window window) {
        if (window != null) flag(window, on(window.getContext()));
    }

    private static void flag(Window window, boolean on) {
        // Setting what is set already would lay the window out again.
        if (on == ((window.getAttributes().flags & WindowManager.LayoutParams.FLAG_SECURE) != 0)) return;
        if (on) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        else window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE);
    }

    private final class Screen implements LockFlow.Screen {
        @Override public boolean on() { return LockGate.on(activity); }
        @Override public long after() { return LockGate.after(activity); }
        @Override public long now() { return SystemClock.elapsedRealtime(); }
        @Override public boolean redrawing() { return activity.isChangingConfigurations(); }
        @Override public boolean screenLock() { return LockGate.screenLock(activity); }
        @Override public boolean alive() { return !activity.isFinishing() && !activity.isDestroyed(); }
        @Override public void hide() { hide.run(); }
        @Override public void show() { show.run(); }
        @Override public void cover() { LockGate.this.cover(); }
        @Override public void uncover() {
            if (cover != null) cover.dismiss();
            cover = null;
        }
        @Override public void describe() { LockGate.this.describe(); }
        @Override public void secure(boolean on) { LockGate.this.secure(on); }
        @Override public boolean ask() { return LockGate.this.ask(); }
    }

    private void cover() {
        Palette palette = Palette.forUiMode(activity.getResources().getConfiguration().uiMode);
        cover = FullScreen.dialog(activity, palette);
        // Covers what is under it at once.
        if (cover.getWindow() != null) cover.getWindow().setWindowAnimations(0);
        int pad = ScreenParts.dp(activity, 24);
        LinearLayout root = new LinearLayout(activity);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setGravity(Gravity.CENTER);
        root.setBackgroundColor(palette.background);
        root.setFitsSystemWindows(true);
        line = ScreenParts.text(activity, "", 16, palette.ink);
        line.setGravity(Gravity.CENTER);
        line.setPadding(pad, pad, pad, pad);
        root.addView(line);
        unlock = ScreenParts.text(activity, "", 16, palette.link);
        unlock.setPadding(pad, pad / 2, pad, pad / 2);
        unlock.setMinHeight(ScreenParts.dp(activity, 48));
        unlock.setGravity(Gravity.CENTER);
        unlock.setFocusable(true);
        unlock.setOnClickListener(v -> {
            if (screenLock(activity)) flow.ask();
            else openSecuritySettings();
        });
        root.addView(unlock);
        cover.setContentView(root);
        cover.setCancelable(false);
        cover.setOnKeyListener((dialog, key, event) -> {
            if (key != KeyEvent.KEYCODE_BACK) return false;
            if (event.getAction() == KeyEvent.ACTION_UP) back.run();
            return true;
        });
        Window window = cover.getWindow();
        if (window != null) {
            FullScreen.apply(window, palette);
            window.addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        }
        root.getViewTreeObserver().addOnWindowFocusChangeListener(focused -> { if (focused) flow.focused(); });
        describe();
        FullScreen.show(cover);
    }

    private void describe() {
        boolean secure = screenLock(activity);
        line.setText(secure ? "Pigeon is locked."
                : "This phone has no screen lock, so Pigeon can’t check it’s you. Set one to open your chats.");
        unlock.setText(secure ? "Unlock" : "Security settings");
    }

    private void openSecuritySettings() {
        try { activity.startActivity(new Intent(Settings.ACTION_SECURITY_SETTINGS)); }
        catch (RuntimeException unavailable) { /* The text says what to do. */ }
    }

    private boolean ask() {
        if (prompt != null) prompt.cancel();
        prompt = new CancellationSignal();
        if (Build.VERSION.SDK_INT < 30) return keyguard(activity, "Unlock Pigeon", UNLOCK_REQUEST);
        Prompt.show(activity, "Unlock Pigeon", prompt, flow::passed);
        return false;
    }

    /**
     * Asks for the phone's lock before a change. From Android 11 {@code passed} runs here; before, the answer
     * comes to {@code onActivityResult} as {@link #CONFIRM_REQUEST}.
     */
    static void confirm(Activity activity, String title, Runnable passed) {
        if (Build.VERSION.SDK_INT >= 30) Prompt.show(activity, title, new CancellationSignal(), passed);
        else keyguard(activity, title, CONFIRM_REQUEST);
    }

    @SuppressWarnings("deprecation") // The way to ask before Android 11's prompt took a screen lock too.
    private static boolean keyguard(Activity activity, String title, int request) {
        KeyguardManager keyguard = activity.getSystemService(KeyguardManager.class);
        Intent confirm = keyguard == null ? null : keyguard.createConfirmDeviceCredentialIntent(title, null);
        if (confirm == null) return false;
        try { activity.startActivityForResult(confirm, request); }
        catch (RuntimeException unavailable) { return false; }
        return true;
    }

    /** Apart, so that older Android never loads it. */
    private static final class Prompt {
        static void show(Activity activity, String title, CancellationSignal cancel, Runnable passed) {
            try {
                new BiometricPrompt.Builder(activity).setTitle(title)
                        .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_WEAK
                                | BiometricManager.Authenticators.DEVICE_CREDENTIAL)
                        .build().authenticate(cancel, activity.getMainExecutor(),
                                new BiometricPrompt.AuthenticationCallback() {
                                    @Override public void onAuthenticationSucceeded(
                                            BiometricPrompt.AuthenticationResult result) {
                                        if (!cancel.isCanceled() && !activity.isDestroyed()) passed.run();
                                    }
                                });
            } catch (RuntimeException unavailable) {
                // Stays as it is; the button asks again.
            }
        }
    }
}
