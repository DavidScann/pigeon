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
                checkDraft();
                checkGif(128, 128);
                checkGif(640, 480);
                android.util.Log.i("OfflineChatCheck", "PASS protected draft and both GIF conversions");
            } catch (Exception failed) {
                android.util.Log.e("OfflineChatCheck", "FAIL " + failed.getClass().getSimpleName());
                runOnUiThread(() -> {
                    if (isDestroyed() || isFinishing()) return;
                    if (view != null) { view.dispose(); view = null; }
                    TextView label = new TextView(this);
                    label.setText("Fixture unavailable");
                    setContentView(label);
                });
            }
        }, "fixture-loader").start();
    }

    private void checkDraft() throws Exception {
        // Separate key slot from the two chats in the fixture.
        String dir = getNoBackupFilesDir().getAbsolutePath();
        int route = NativeWebSession.SEND_PLAIN;
        byte[] key = NativeE2eeKey.loadOrCreate(NativeSessionStore.forE2eeDeviceKey(getApplicationContext()), "7");
        try {
            if (NativeWebSession.draftNative(dir,"7",key,route,"state-thread","fixture","m1") == null)
                throw new java.io.IOException();
            String[] saved = NativeWebSession.draftNative(dir,"7",key,route,"state-thread",null,null);
            if (saved == null || !"fixture".equals(saved[0]) || !"m1".equals(saved[1])
                    || !"synthetic oranges".equals(saved[2])) throw new IllegalStateException();
            if (NativeWebSession.draftNative(dir,"7",key,route,"state-thread","",null) == null)
                throw new java.io.IOException();
        } finally { java.util.Arrays.fill(key, (byte)0); }
    }

    private void checkGif(int sourceWidth, int expectedWidth) throws Exception {
        byte[] bytes;
        try (java.io.InputStream in = getAssets().open("test-" + sourceWidth + ".gif")) {
            bytes = AttachmentInput.read(in, -1);
        }
        GifTranscoder.Result result = GifTranscoder.transcode(getApplicationContext(), bytes);
        if (result.preview.isRecycled() || result.width != expectedWidth || result.height != expectedWidth / 2
                || result.thumbnail.length == 0 || result.mp4.length == 0) throw new IllegalStateException();
        int first = result.preview.getPixel(10, 10);
        if (android.graphics.Color.red(first) < 180 || android.graphics.Color.blue(first) > 70)
            throw new IllegalArgumentException();
        result.preview.recycle();
        android.media.MediaMetadataRetriever meta = new android.media.MediaMetadataRetriever();
        try {
            meta.setDataSource(ChatPlayer.source(result.mp4));
            long ms = Long.parseLong(meta.extractMetadata(android.media.MediaMetadataRetriever.METADATA_KEY_DURATION));
            if (ms < 700 || ms > 1300) throw new java.io.IOException();
            android.graphics.Bitmap last = meta.getFrameAtTime(850000, android.media.MediaMetadataRetriever.OPTION_CLOSEST);
            if (last == null || last.getWidth() != expectedWidth || android.graphics.Color.blue(last.getPixel(10, 10)) < 170)
                throw new IllegalStateException();
            last.recycle();
            android.util.Log.i("OfflineChatCheck", "GIF " + sourceWidth + " to " + result.width + ", duration " + ms);
        } finally { meta.release(); }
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
