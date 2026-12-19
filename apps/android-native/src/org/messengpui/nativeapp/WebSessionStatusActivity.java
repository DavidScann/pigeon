package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.Intent;
import android.graphics.Color;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.Gravity;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.io.File;
import java.util.Arrays;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONObject;

/**
 * Starts the saved Facebook web session in read-only mode and reports progress.
 *
 * <p>If no session is saved, this opens {@link WebSessionLoginActivity} first. The screen shows
 * only counts and states. Threads and plain-text messages go into a per-account inbox database.
 * Sending stays disabled here.
 */
public final class WebSessionStatusActivity extends Activity {
    private static final int SIGN_IN_REQUEST = 1;
    private static final long POLL_MS = 1000;
    /** How long sign-out waits for Messenger to answer the request to remove this phone. */
    private static final long E2EE_REMOVAL_MS = 15_000;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private TextView status, detail, openInbox, enableE2ee;
    private LinearLayout statusRoot;
    private long handle;
    private String accountId;
    private boolean signInAttempted, e2eeKeyUnavailable;
    // The inbox replaces this screen's content but never ends the session this activity owns.
    private NativeInboxView inboxView;
    private String inboxPath, lastSignature = "";

    private final Runnable poll = new Runnable() {
        @Override public void run() {
            if (handle == 0 || isDestroyed()) return;
            String snapshot = NativeWebSession.statusNative(handle);
            render(snapshot);
            publishIfChanged(snapshot);
            main.postDelayed(this, POLL_MS);
        }
    };

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        float density = getResources().getDisplayMetrics().density;
        int pad = Math.round(20 * density);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.WHITE);
        root.setFitsSystemWindows(true);
        root.setPadding(pad, pad, pad, pad);
        TextView title = new TextView(this);
        title.setText("Facebook connection");
        title.setTextColor(0xff050505);
        title.setTextSize(22);
        status = new TextView(this);
        status.setTextColor(0xff050505);
        status.setTextSize(17);
        status.setPadding(0, pad, 0, pad / 2);
        detail = new TextView(this);
        detail.setTextColor(0xff65676b);
        detail.setTextSize(14);
        LinearLayout actions = new LinearLayout(this);
        actions.setGravity(Gravity.END);
        actions.setPadding(0, pad, 0, 0);
        openInbox = action("Open inbox", this::showInbox);
        openInbox.setVisibility(View.GONE);
        actions.addView(openInbox);
        // Shown only while the device is not registered. Registration happens on this tap and nowhere else.
        enableE2ee = action("Enable encrypted chats", this::enableEncryptedChats);
        enableE2ee.setVisibility(View.GONE);
        actions.addView(enableE2ee);
        actions.addView(action("Sign out", this::signOut));
        actions.addView(action("Close", this::finish));
        root.addView(title);
        root.addView(status);
        root.addView(detail);
        root.addView(actions);
        statusRoot = root;
        setContentView(root);
        status.setText("Loading the saved session…");
        loadAndStart();
    }

    private TextView action(String label, Runnable click) {
        TextView view = new TextView(this);
        int pad = Math.round(12 * getResources().getDisplayMetrics().density);
        view.setText(label);
        view.setTextColor(0xff0064e0);
        view.setTextSize(16);
        view.setPadding(pad, pad, pad, pad);
        view.setOnClickListener(v -> click.run());
        return view;
    }

    private void loadAndStart() {
        final NativeSessionStore store = NativeSessionStore.forWebSession(getApplicationContext());
        final File dir = getNoBackupFilesDir();
        worker.execute(() -> {
            long started = 0;
            String account = null;
            boolean missing = false, failed = false, keyFailed = false;
            try (NativeSessionStore.Candidate candidate = store.readCandidate()) {
                if (candidate == null) {
                    missing = true;
                } else {
                    account = candidate.accountId();
                    byte[] bytes = candidate.takeBytes();
                    byte[] e2eeKey = null;
                    try {
                        // Its own Keystore namespace. If the key cannot be opened the encrypted client stays off.
                        try { e2eeKey = NativeE2eeKey.loadOrCreate(NativeSessionStore.forE2eeDeviceKey(getApplicationContext()), account); }
                        catch (NativeSessionStore.StoreException e) { keyFailed = true; }
                        // The account is a validated decimal ID, so it is safe in a file name.
                        String inbox = new File(dir, "web-inbox-" + account + ".sqlite").getAbsolutePath();
                        started = NativeWebSession.startNative(bytes, inbox, false, e2eeKey);
                    } finally {
                        Arrays.fill(bytes, (byte) 0);
                        if (e2eeKey != null) Arrays.fill(e2eeKey, (byte) 0);
                    }
                    failed = started == 0;
                }
            } catch (NativeSessionStore.StoreException e) {
                failed = true;
            }
            final long result = started;
            final String owner = account;
            final boolean none = missing, broken = failed, noKey = keyFailed;
            main.post(() -> {
                if (isDestroyed()) { if (result != 0) NativeWebSession.stopNative(result); return; }
                if (none) { requestSignIn(); return; }
                if (broken) { status.setText("The saved session could not be read. Sign out, then sign in again."); return; }
                handle = result;
                accountId = owner;
                e2eeKeyUnavailable = noKey;
                main.post(poll);
            });
        });
    }

    private void enableEncryptedChats() {
        if (handle == 0) return;
        // Hide at once so a second tap cannot be made; Rust accepts only the first request anyway.
        enableE2ee.setVisibility(View.GONE);
        if (!NativeWebSession.registerE2eeNative(handle)) status.setText("Encrypted chats could not be enabled right now.");
    }

    private void requestSignIn() {
        if (signInAttempted) { status.setText("Not signed in."); return; }
        signInAttempted = true;
        startActivityForResult(new Intent(this, WebSessionLoginActivity.class), SIGN_IN_REQUEST);
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != SIGN_IN_REQUEST) return;
        if (result == RESULT_OK) { status.setText("Signed in. Starting…"); loadAndStart(); }
        else if (result == WebSessionLoginActivity.RESULT_STORAGE_FAILED)
            status.setText("The session could not be saved on this device. If another account is saved, sign out first.");
        else finish();
    }

    private void signOut() {
        // Take the session over from the poll loop; the worker below ends it.
        main.removeCallbacks(poll);
        final long session = handle;
        handle = 0;
        enableE2ee.setVisibility(View.GONE);
        status.setText("Signing out…");
        final String account = accountId;
        final File dir = getNoBackupFilesDir();
        final NativeSessionStore store = NativeSessionStore.forWebSession(getApplicationContext());
        final NativeSessionStore keyStore = NativeSessionStore.forE2eeDeviceKey(getApplicationContext());
        worker.execute(() -> {
            // First ask the encrypted client to remove this phone from the Messenger devices. Whatever
            // happens there, the local sign-out below goes ahead.
            int removal = 0;
            if (session != 0) {
                removal = NativeWebSession.signOutE2eeNative(session, E2EE_REMOVAL_MS);
                NativeWebSession.stopNative(session);
            }
            boolean cleared = false;
            String owner = account;
            try {
                if (owner == null) {
                    try (NativeSessionStore.Candidate candidate = store.readCandidate()) {
                        if (candidate != null) owner = candidate.accountId();
                    }
                }
                // The device state and its key go with the session. The web cookies are cleared last.
                if (owner != null) {
                    if (!NativeE2eeKey.eraseStateFiles(dir, owner)) removal |= 16;
                    try { NativeE2eeKey.discard(keyStore, owner); } catch (NativeSessionStore.StoreException e) { removal |= 16; }
                    store.clear(owner);
                }
                cleared = true;
            } catch (NativeSessionStore.StoreException ignored) { }
            final boolean ok = cleared;
            final String removed = NativeE2eeText.removal(removal);
            main.post(() -> {
                if (isDestroyed()) return;
                status.setText(ok ? "Signed out on this device." : "Sign-out could not finish. Try again.");
                detail.setText(removed);
            });
        });
    }

    /** Show the saved conversations. The session keeps syncing underneath while this is open. */
    private void showInbox() {
        if (inboxView != null || handle == 0 || accountId == null || isDestroyed()) return;
        float density = getResources().getDisplayMetrics().density;
        inboxPath = new File(getNoBackupFilesDir(), "web-inbox-" + accountId + ".sqlite").getAbsolutePath();
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.WHITE);
        root.setFitsSystemWindows(true);
        NativeInboxController controller = NativeInboxController.forReader(
                inboxPath, accountId, new NativeWebInbox.Reader(), null);
        controller.start();
        setContentView(root);
        inboxView = new NativeInboxView(this, root, controller, density, this::closeInbox);
        lastSignature = "";
    }

    private void closeInbox() {
        if (inboxView == null) return;
        inboxView.dispose();
        inboxView = null;
        if (!isDestroyed()) setContentView(statusRoot);
    }

    @Override public void onBackPressed() {
        if (inboxView != null) inboxView.back();
        else super.onBackPressed();
    }

    // The sync writes without going through Java, so tell the open inbox when its counts moved.
    private void publishIfChanged(String snapshot) {
        if (inboxView == null || inboxPath == null) return;
        String signature = signature(snapshot);
        if (signature.equals(lastSignature)) return;
        lastSignature = signature;
        NativeInbox.Changes.publish(inboxPath, accountId);
    }

    static String signature(String snapshot) {
        try {
            JSONObject s = new JSONObject(snapshot);
            JSONObject e = s.optJSONObject("e2ee");
            return s.optLong("threads") + ":" + s.optLong("encrypted_threads") + ":" + s.optLong("messages")
                    + ":" + (e == null ? 0 : e.optLong("saved"));
        } catch (Exception e) {
            return "";
        }
    }

    @Override protected void onResume() {
        super.onResume();
        // A pause can span several syncs. Re-read once when the screen returns.
        if (inboxView != null && inboxPath != null) NativeInbox.Changes.publish(inboxPath, accountId);
    }

    private void stopSession() {
        main.removeCallbacks(poll);
        if (handle != 0) { NativeWebSession.stopNative(handle); handle = 0; }
    }

    @Override protected void onDestroy() {
        if (inboxView != null) { inboxView.dispose(); inboxView = null; }
        stopSession();
        worker.shutdown();
        super.onDestroy();
    }

    private void render(String json) {
        JSONObject s;
        try { s = new JSONObject(json); } catch (Exception e) { status.setText("Status unavailable."); return; }
        String phase = s.optString("phase");
        long threads = s.optLong("threads"), encrypted = s.optLong("encrypted_threads"), messages = s.optLong("messages");
        String counts = threads + " conversations (" + (threads - encrypted) + " without end-to-end encryption, "
                + encrypted + " encrypted). " + messages + " messages saved on this device.";
        switch (phase) {
            case "starting": case "bootstrapping": status.setText("Loading your Facebook session…"); break;
            case "connecting": status.setText("Connecting to Messenger…"); break;
            case "syncing": status.setText("Syncing…"); break;
            case "live": status.setText("Connected (read-only)."); break;
            case "stopped": status.setText("Stopped."); break;
            case "disconnected": status.setText(s.optBoolean("permanent")
                    ? "Facebook ended this session. Sign out, then sign in again." : "The connection closed."); break;
            case "failed": status.setText(explain(s.optString("error"))); break;
            default: status.setText("Not running.");
        }
        long errors = s.optLong("protocol_errors");
        long synced = s.optLong("databases_synced");
        StringBuilder text = new StringBuilder(counts).append("\nSync groups finished: ").append(synced).append("/3");
        org.json.JSONArray databases = s.optJSONArray("synced_databases");
        if (databases != null && databases.length() > 0) {
            text.append(" (");
            for (int i = 0; i < databases.length(); i++) text.append(i == 0 ? "" : ", ").append(databases.optLong(i));
            text.append(')');
        }
        text.append('.');
        if (errors > 0) text.append("\nUnreadable server messages: ").append(errors).append('.');
        // Details name protocol fields and numbers only, never conversation content.
        org.json.JSONArray details = s.optJSONArray("error_details");
        if (details != null) for (int i = 0; i < details.length(); i++) text.append("\n• ").append(details.optString(i));
        JSONObject e2ee = s.optJSONObject("e2ee");
        String e2eePhase = e2ee == null ? "off" : e2ee.optString("phase", "off");
        if (e2eeKeyUnavailable) {
            text.append("\nEncrypted chats are unavailable: this phone's key for them could not be opened.");
        } else {
            text.append('\n').append(NativeE2eeText.summary(e2eePhase, e2ee == null || e2ee.isNull("error") ? null : e2ee.optString("error"),
                    e2ee == null ? 0 : e2ee.optLong("saved"), e2ee == null ? 0 : e2ee.optLong("decrypt_failures"),
                    e2ee == null ? 0 : e2ee.optLong("unmapped"), e2ee == null ? 0 : e2ee.optLong("other")));
        }
        org.json.JSONArray e2eeDetails = e2ee == null ? null : e2ee.optJSONArray("error_details");
        if (e2eeDetails != null) for (int i = 0; i < e2eeDetails.length(); i++) text.append("\n• ").append(e2eeDetails.optString(i));
        detail.setText(text);
        enableE2ee.setVisibility(NativeE2eeText.canEnable(e2eePhase) ? View.VISIBLE : View.GONE);
        // Open the inbox only when the session is live. An already open inbox stays open.
        openInbox.setVisibility(phase.equals("live") ? View.VISIBLE : View.GONE);
        // The encrypted client runs on its own thread, so keep polling while it is still active.
        if ((phase.equals("failed") || phase.equals("disconnected") || phase.equals("stopped")) && !NativeE2eeText.active(e2eePhase))
            main.removeCallbacks(poll);
    }

    private static String explain(String error) {
        switch (error) {
            case "logged_out": return "Facebook says this session is signed out. Sign out here, then sign in again.";
            case "checkpoint": return "Facebook wants you to confirm this sign-in. Complete the check on facebook.com, then sign in again.";
            case "account_mismatch": return "Facebook returned a different account than the saved session.";
            case "invalid_session": return "The saved session is incomplete. Sign out, then sign in again.";
            case "bootstrap_parse": return "Facebook's page changed in a way this version cannot read yet.";
            case "unexpected_page": return "Facebook returned an unexpected page.";
            case "connect": return "The Messenger connection could not be opened.";
            case "gateway": return "The Messenger connection rejected a request.";
            case "http": return "Network error while loading Facebook.";
            case "storage": return "Messages could not be saved on this device.";
            default: return "The connection failed (" + error + ").";
        }
    }
}
