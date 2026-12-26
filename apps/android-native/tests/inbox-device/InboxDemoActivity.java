package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.os.Bundle;
import android.widget.Toast;
import java.io.IOException;

/** Entry point for the permission-free Inbox test APK only. */
public final class InboxDemoActivity extends Activity {
    private boolean resumed;
    private boolean complete;
    private boolean failed;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        Context app = getApplicationContext();
        new Thread(() -> {
            try {
                InboxSeed.seedOnce(app);
                runOnUiThread(() -> onSeeded(false));
            } catch (IOException | RuntimeException error) {
                runOnUiThread(() -> onSeeded(true));
            }
        }, "inbox-demo-seed").start();
    }

    private void onSeeded(boolean error) {
        failed = error;
        complete = true;
        launchIfReady();
    }

    @Override protected void onResume() {
        super.onResume();
        resumed = true;
        launchIfReady();
    }

    @Override protected void onPause() {
        resumed = false;
        super.onPause();
    }

    private void launchIfReady() {
        if (!complete || !resumed || isFinishing() || isDestroyed()) return;
        complete = false;
        Toast.makeText(getApplicationContext(), failed ? "Couldn’t prepare the local inbox."
                : "Open local inbox · Local account ID is demo", Toast.LENGTH_SHORT).show();
        if (!failed) {
            getSharedPreferences("native-rust-state", MODE_PRIVATE).edit().putBoolean("local_demo", true).apply();
            startActivity(new Intent(this, MainActivity.class));
        }
        finish();
    }
}
