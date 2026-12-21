package org.messengpui.nativeapp;

import android.app.Activity;
import android.os.Bundle;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.function.Consumer;

/** A separate package with no permissions, real inbox reader and a sender that always refuses. */
public final class ChatFixtureActivity extends Activity {
    private NativeInboxView view;
    private WebChatTools features;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        new Thread(() -> {
            try {
                InboxSeed.seedOnce(getApplicationContext());
                String path = InboxSeed.existingPath(getApplicationContext());
                // Only the synthetic package's own no-backup directory and Keystore.
                java.util.Arrays.fill(NativeE2eeKey.loadOrCreate(
                        NativeSessionStore.forE2eeDeviceKey(getApplicationContext()), "7"), (byte)0);
                java.nio.file.Path db = getNoBackupFilesDir().toPath().resolve("web-inbox-7.sqlite");
                if (java.nio.file.Files.notExists(db)) {
                    java.nio.file.Files.copy(new java.io.File(path).toPath(), db);
                }
                runOnUiThread(() -> ready(path));
            } catch (Exception failed) {
                runOnUiThread(() -> {
                    TextView label = new TextView(this);
                    label.setText("Fixture unavailable");
                    setContentView(label);
                });
            }
        }, "fixture-loader").start();
    }

    private void ready(String path) {
        if (isDestroyed() || isFinishing()) return;
        NativeSendFlow.Sender stub = new NativeSendFlow.Sender() {
            @Override public boolean allowed() { return true; }
            @Override public void checkThread(String thread, Consumer<NativeSendFlow.Kind> done) {
                done.accept("state-thread".equals(thread) ? NativeSendFlow.Kind.ENCRYPTED : NativeSendFlow.Kind.PLAIN);
            }
            @Override public long send(String thread, NativeSendFlow.Kind kind, String text) { return 0; }
            @Override public NativeSendFlow.Outcome outcome(long request) { return null; }
            @Override public boolean live() { return false; }
        };
        NativeInboxController controller = NativeInboxController.forReader(path, "7", new NativeWebInbox.Reader(stub), null);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setFitsSystemWindows(true);
        features = new WebChatTools(this, "7");
        root.setBackgroundColor(features.palette().background);
        setContentView(root);
        controller.start();
        view = new NativeInboxView(this, root, controller, getResources().getDisplayMetrics().density, this::finish, features);
    }

    @Override public void onBackPressed() { if (view != null) view.back(); else finish(); }
    @Override protected void onPause() {
        if (view != null) view.pauseTyping();
        if (features != null) features.pause();
        super.onPause();
    }
    @Override protected void onDestroy() { if (view != null) view.dispose(); super.onDestroy(); }
}
