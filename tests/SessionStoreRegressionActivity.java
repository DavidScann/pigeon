package org.messengpui.nativeapp;

import android.app.Activity;
import android.os.Bundle;
import android.os.Process;
import android.os.Build;
import android.util.DisplayMetrics;
import android.view.Display;
import android.view.WindowManager;
import android.widget.TextView;
import java.util.Locale;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.attribute.PosixFilePermissions;
import java.security.KeyStore;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import javax.crypto.SecretKey;
import org.json.JSONObject;

/** Isolated helper application: synthetic data only, no network permission, never a real account. */
public final class SessionStoreRegressionActivity extends Activity {
    private static final String ACCOUNT = "synthetic-session-account-100001";
    private static final String OTHER = "synthetic-session-account-200002";
    private static final byte[] FIRST = "synthetic-local-candidate-first-not-an-auth-token".getBytes(StandardCharsets.UTF_8);
    private static final byte[] SECOND = "synthetic-local-candidate-second-not-an-auth-token".getBytes(StandardCharsets.UTF_8);
    private int checks;
    private TextView status;
    private interface Operation { void run() throws Exception; }
    @Override public void onCreate(Bundle saved) {
        super.onCreate(saved);
        status = new TextView(this); status.setText("Checking protected synthetic session"); setContentView(status);
        final Path candidateFile = getNoBackupFilesDir().toPath().resolve("native-session-v1/candidate.bin");
        final String requested = getIntent().getStringExtra("phase");
        final String phase = "resume".equals(requested) || (requested == null && Files.exists(candidateFile)) ? "resume" : "seed";
        new Thread(() -> runRegression(phase), "session-keystore-regression").start();
    }
    private void check(boolean condition) { if (!condition) throw new AssertionError("Synthetic session invariant"); checks++; }
    private void fails(NativeSessionStore.Failure expected, Operation operation) throws Exception {
        try { operation.run(); throw new AssertionError("Expected protected session rejection"); }
        catch (NativeSessionStore.StoreException failure) { check(failure.failure == expected); }
    }
    private byte[] read(NativeSessionStore store, String account) throws Exception {
        try (NativeSessionStore.Candidate candidate = store.readCandidate(account)) { check(candidate != null); return candidate.takeBytes(); }
    }
    private List<String> keys(KeyStore store) throws Exception {
        java.util.ArrayList<String> result = new java.util.ArrayList<>();
        for (String alias : Collections.list(store.aliases())) if (alias.startsWith("messengpui.native.session.v1.")) result.add(alias);
        return result;
    }
    private void seed(NativeSessionStore store, Path directory, Path file) throws Exception {
        check(store.readCandidate() == null);
        store.saveCandidate(ACCOUNT, FIRST);
        check(Arrays.equals(FIRST, read(store, ACCOUNT)));
        try (NativeSessionStore.Candidate candidate = store.readCandidate()) { check(ACCOUNT.equals(candidate.accountId())); }
        check(Files.getPosixFilePermissions(directory).equals(PosixFilePermissions.fromString("rwx------")));
        check(Files.getPosixFilePermissions(file).equals(PosixFilePermissions.fromString("rw-------")));
        byte[] old = Files.readAllBytes(file);
        String disk = new String(old, StandardCharsets.ISO_8859_1);
        check(!disk.contains(ACCOUNT) && !disk.contains(new String(FIRST, StandardCharsets.UTF_8)));
        fails(NativeSessionStore.Failure.ACCOUNT_MISMATCH, () -> store.readCandidate(OTHER));
        fails(NativeSessionStore.Failure.ACCOUNT_MISMATCH, () -> store.saveCandidate(OTHER, SECOND));
        store.saveCandidate(ACCOUNT, SECOND); byte[] latest = Files.readAllBytes(file);
        Files.write(file, old);
        fails(NativeSessionStore.Failure.INCONSISTENT, () -> store.readCandidate());
        Files.write(file, latest);
        byte[] damaged = latest.clone(); damaged[damaged.length - 1] ^= 1; Files.write(file, damaged);
        fails(NativeSessionStore.Failure.CORRUPT, () -> store.readCandidate());
        Files.write(file, latest);
        KeyStore keystore = KeyStore.getInstance("AndroidKeyStore"); keystore.load(null);
        check(keys(keystore).size() == 1);
        SecretKey key = (SecretKey) keystore.getKey(keys(keystore).get(0), null);
        check(key != null && key.getEncoded() == null);
        store.saveCandidate(ACCOUNT, FIRST);
    }
    private void resume(NativeSessionStore store, Path file) throws Exception {
        check(Arrays.equals(FIRST, read(store, ACCOUNT)));
        byte[] old = Files.readAllBytes(file);
        store.clear(ACCOUNT); check(store.readCandidate() == null);
        byte[] tombstone = Files.readAllBytes(file);
        fails(NativeSessionStore.Failure.ACCOUNT_MISMATCH, () -> store.clear(OTHER));
        Files.write(file, old);
        fails(NativeSessionStore.Failure.INCONSISTENT, () -> store.readCandidate());
        Files.write(file, tombstone);
        store.clear(ACCOUNT); check(store.readCandidate() == null);
        store.saveCandidate(OTHER, SECOND); check(Arrays.equals(SECOND, read(store, OTHER)));
        KeyStore keystore = KeyStore.getInstance("AndroidKeyStore"); keystore.load(null);
        check(keys(keystore).size() == 1);
        keystore.deleteEntry(keys(keystore).get(0));
        fails(NativeSessionStore.Failure.INCONSISTENT, () -> store.readCandidate());
    }
    private JSONObject publicDeviceFacts() {
        JSONObject device = new JSONObject();
        try {
            DisplayMetrics metrics = new DisplayMetrics();
            WindowManager manager = (WindowManager) getSystemService(WINDOW_SERVICE);
            Display display = manager == null ? null : manager.getDefaultDisplay();
            int width = 0, height = 0;
            if (display != null) { display.getMetrics(metrics); android.graphics.Point size = new android.graphics.Point(); display.getSize(size); width = size.x; height = size.y; }
            device.put("http_agent", System.getProperty("http.agent"));
            device.put("locale", Locale.getDefault().toString());
            device.put("manufacturer", Build.MANUFACTURER); device.put("brand", Build.BRAND);
            device.put("model", Build.MODEL); device.put("android_release", Build.VERSION.RELEASE);
            device.put("cpu_abi", Build.CPU_ABI); device.put("cpu_abi2", Build.CPU_ABI2);
            device.put("density", metrics.density); device.put("width_px", width); device.put("height_px", height);
        } catch (Exception ignored) { }
        return device;
    }
    private void runRegression(String phase) {
        JSONObject result = new JSONObject(); boolean passed = false;
        try {
            NativeSessionStore store = new NativeSessionStore(this);
            Path directory = getNoBackupFilesDir().toPath().resolve("native-session-v1");
            Path file = directory.resolve("candidate.bin");
            if ("seed".equals(phase)) seed(store, directory, file); else resume(store, file);
            passed = true;
        } catch (Throwable failure) {
            try {
                result.put("error_class", failure.getClass().getSimpleName());
                if (failure instanceof NativeSessionStore.StoreException) {
                    NativeSessionStore.StoreException store = (NativeSessionStore.StoreException) failure;
                    result.put("failure", store.failure.name()); result.put("outcome", store.outcome.name());
                }
            } catch (Exception ignored) { }
        }
        try {
            result.put("schema_version", 1); result.put("synthetic_only", true);
            result.put("phase", phase); result.put("status", passed ? "PASS" : "FAIL");
            result.put("checks", checks); result.put("pid", Process.myPid());
            result.put("device", publicDeviceFacts());
            Files.write(getFilesDir().toPath().resolve("session-runtime-result.json"), result.toString().getBytes(StandardCharsets.UTF_8));
        } catch (Exception ignored) { passed = false; }
        final boolean outcome = passed;
        runOnUiThread(() -> status.setText(outcome ? "Protected synthetic session PASS" : "Protected synthetic session FAIL"));
    }
}
