package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.view.Gravity;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.io.File;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * The target for Android's Share. It waits for the saved session, then opens the same chat list as Forward.
 * Nothing is sent until the person presses Send for a chat, whatever the other app asks for.
 */
public final class ShareActivity extends Activity {
    private static final long POLL_MS = 300, START_GRACE_MS = 5_000;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final Runnable poll = this::poll;
    private TextView line;
    private WebChatTools tools;
    private long started;
    /** The list was closed, but what was pressed in it may still be on its way. */
    private boolean leaving;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        Palette palette = Palette.forUiMode(getResources().getConfiguration().uiMode);
        int pad = Math.round(24 * getResources().getDisplayMetrics().density);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setGravity(Gravity.CENTER);
        root.setBackgroundColor(palette.background);
        root.setFitsSystemWindows(true);
        line = new TextView(this);
        line.setTextColor(palette.ink);
        line.setTextSize(16);
        line.setGravity(Gravity.CENTER);
        line.setPadding(pad, pad, pad, pad);
        root.addView(line);
        setContentView(root);
        line.setText("Connecting to Messenger…");
        started = SystemClock.elapsedRealtime();
        try { MessengerSyncService.start(getApplicationContext()); }
        catch (RuntimeException refused) { line.setText("The connection service could not start."); return; }
        main.post(poll);
    }

    private void poll() {
        if (isFinishing() || isDestroyed() || tools != null) return;
        MessengerSyncState.Snapshot now = MessengerSyncState.get();
        if (MessengerSyncState.signingOut) { finish(); return; }
        switch (now.phase) {
            case NO_SESSION: case BROKEN:
                line.setText("Open Messenger and sign in, then share again.");
                return;
            case RUNNING:
                if (now.account != null && now.handle != 0) { open(now.account); return; }
                break;
            case IDLE:
                if (SystemClock.elapsedRealtime() - started >= START_GRACE_MS) {
                    line.setText("Messenger could not connect. Try again.");
                    return;
                }
                break;
            default: break;
        }
        main.postDelayed(poll, POLL_MS);
    }

    @SuppressWarnings("deprecation")
    private void open(String account) {
        NativeSendSetting.Store settings = NativeSendSetting.of(
                getSharedPreferences(MessengerSyncService.PREFERENCES, MODE_PRIVATE));
        if (!NativeSendSetting.allowed(settings, account)) {
            line.setText("Sending is off. Open Messenger, tap ←, turn on Allow sending, then share again.");
            return;
        }
        File inbox = new File(getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite");
        tools = new WebChatTools(this, account, () -> new NativeSessionSender(settings, account, inbox, worker,
                task -> main.post(task), new NativeSendFlow.Tracking()));
        line.setText("");
        Intent intent = getIntent();
        Uri file = null;
        try { file = intent.getParcelableExtra(Intent.EXTRA_STREAM); }
        catch (RuntimeException malformed) { /* Treated as no file. */ }
        String problem = tools.share(intent.getCharSequenceExtra(Intent.EXTRA_TEXT), file, intent.getType(),
                failure -> { if (failure == null) { leaving = true; finish(); } else line.setText(failure); },
                this::release);
        if (problem != null) line.setText(problem);
    }

    private void release() {
        WebChatTools closing = tools;
        tools = null;
        worker.shutdown();
        // Disposing ends an open list, which calls this again.
        if (closing != null) closing.dispose();
    }

    @Override protected void onPause() {
        if (tools != null) tools.pause();
        super.onPause();
    }

    @Override protected void onDestroy() {
        main.removeCallbacks(poll);
        // After the list was closed, its last send releases everything.
        if (!leaving) release();
        super.onDestroy();
    }
}
