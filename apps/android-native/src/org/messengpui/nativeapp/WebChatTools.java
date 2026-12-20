package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.database.Cursor;
import android.graphics.*;
import android.graphics.drawable.*;
import android.net.Uri;
import android.os.Build;
import android.provider.OpenableColumns;
import android.util.LruCache;
import android.view.Gravity;
import android.view.View;
import android.widget.*;
import java.io.*;
import java.nio.ByteBuffer;
import java.util.Arrays;
import java.util.HashSet;
import java.util.Set;
import java.util.WeakHashMap;
import java.util.concurrent.*;

/** Account-scoped UI for one inbox. No storage permission or persistent plaintext media cache. */
final class WebChatTools implements NativeInboxView.Features {
    private static final int PICK = 71, EXPORT = 72, LIMIT = 8 * 1024 * 1024;
    private static final int[] COLORS = {0xff0060df, 0xff7436c9, 0xffb62061, 0xff006c58, 0xffb3410a, 0xff343a48};
    private static final String[] THEMES = {"Ocean blue", "Violet", "Berry", "Pine", "Sunset", "Graphite"};
    private static final String[] EMOJI = ("😀 😄 😂 🥹 😍 🥰 😘 🤗 😎 🤩 😅 🤣 🫠 🙃 😇 🤔 🤫 🫡 😴 😭 😤 😱 🥺 😔 "
            + "❤️ 🧡 💛 💚 💙 💜 🩷 🤍 💔 💕 💯 🔥 ✨ 🎉 🙌 👏 👍 👎 👋 🤝 🙏 🫶 💪 🤞 "
            + "🐶 🐱 🐼 🐣 🌞 🌙 ⭐ 🌹 🌻 🍀 🍕 🍜 🍰 ☕ 🧋 🍻 🎵 🎮 🏠 🛵 🌏 ✅ 📸 🚀").split(" ");

    private final Activity activity;
    private final String account;
    private final SharedPreferences themes;
    private final Palette palette;
    private final ThreadPoolExecutor pictures = new ThreadPoolExecutor(2, 2, 10, TimeUnit.SECONDS,
            new ArrayBlockingQueue<>(20), new ThreadPoolExecutor.AbortPolicy());
    private final ExecutorService files = Executors.newSingleThreadExecutor();
    private final WeakHashMap<TextView,String> bound = new WeakHashMap<>();
    private final Set<String> loading = new HashSet<>();
    private final LruCache<String,Bitmap> cache = new LruCache<String,Bitmap>(2 * 1024 * 1024) {
        @Override protected int sizeOf(String key, Bitmap bitmap) { return bitmap.getAllocationByteCount(); }
    };
    private volatile boolean disposed;
    private AlertDialog dialog;
    private AlertDialog playback;
    private NativeSendBar target;
    private String targetThread;
    private boolean asSticker;
    private byte[] exporting;
    private final StickerRecents recents;
    private StickerTray tray;

    WebChatTools(Activity activity, String account) {
        this.activity = activity;
        this.account = account;
        themes = activity.getSharedPreferences("chat-colors-" + account, Context.MODE_PRIVATE);
        palette = Palette.forUiMode(activity.getResources().getConfiguration().uiMode);
        String stickerFile = StickerRecents.preferencesName(account);
        final SharedPreferences stickerPrefs = stickerFile == null ? null : activity.getSharedPreferences(stickerFile, Context.MODE_PRIVATE);
        recents = new StickerRecents(new StickerRecents.Store() {
            public String read() { return stickerPrefs == null ? null : stickerPrefs.getString("recent", null); }
            public void write(String value) { if (stickerPrefs != null) stickerPrefs.edit().putString("recent", value).apply(); }
        });
        pictures.allowCoreThreadTimeOut(true);
    }

    private long handle() {
        MessengerSyncState.Snapshot s = MessengerSyncState.get();
        return !disposed && !MessengerSyncState.signingOut && account.equals(s.account) ? s.handle : 0;
    }

    private int dp(int n) { return Math.round(activity.getResources().getDisplayMetrics().density * n); }
    private void note(String text) { if (!disposed) Toast.makeText(activity,text,Toast.LENGTH_SHORT).show(); }
    private void show(AlertDialog next) {
        if (dialog != null) dialog.dismiss();
        if (disposed || activity.isFinishing() || activity.isDestroyed()) return;
        dialog = next;
        next.show();
    }

    void pause() {
        if (playback != null) playback.dismiss();
    }

    @Override public void dispose() {
        disposed = true;
        if (dialog != null) dialog.dismiss();
        closeTray();
        pictures.shutdownNow();
        files.shutdownNow();
        bound.clear();
        cache.evictAll();
        exporting = null;
        target = null;
    }

    @Override public Palette palette() { return palette; }

    /**
     * The color for this chat's outgoing bubbles. Implementation choice, in this order: the color picked on
     * this device, then the color the chat's participants chose (read only, from the server), then the
     * palette default. The server color is never written back.
     */
    @Override public int accent(String thread) {
        if (thread == null) return palette.outgoing;
        if (themes.contains(thread)) return themes.getInt(thread, palette.outgoing);
        long handle = handle();
        int server = handle == 0 ? 0 : serverColor(handle, thread);
        return server != 0 ? server : palette.outgoing;
    }

    private static int serverColor(long handle, String thread) {
        try { return NativeWebSession.themeNative(handle, thread); }
        catch (UnsatisfiedLinkError | RuntimeException unavailable) { return 0; }
    }

    @Override public void call(String thread, boolean video) { CallHandoff.confirm(activity, account, thread, video); }

    @Override public void options(String thread, Runnable refresh) {
        if (thread == null) return;
        show(new AlertDialog.Builder(activity).setTitle("Chat options")
                .setItems(new String[]{"Chat color (this device only)", "Open Meta’s Messenger for calls"}, (d,index) -> {
                    if (index == 0) chooseColor(thread,refresh);
                    else {
                        Intent intent = MessageNotifier.official(activity);
                        if (intent == null) note("Use Messenger on another device for calls");
                        else try { activity.startActivity(intent); }
                        catch (RuntimeException unavailable) { note("Could not open Messenger"); }
                    }
                }).setNegativeButton("Cancel",null).create());
    }

    private void chooseColor(String thread, Runnable refresh) {
        int own = themes.contains(thread) ? themes.getInt(thread, 0) : 0, selected = -1;
        for (int i=0;i<COLORS.length;i++) if (own==COLORS[i]) selected=i;
        show(new AlertDialog.Builder(activity).setTitle("Chat color on this device only")
                .setSingleChoiceItems(THEMES, selected, (d,i) -> {
                    themes.edit().putInt(thread,COLORS[i]).apply();
                    refresh.run();
                    d.dismiss();
                })
                // Drops only this device's choice, so the chat shows the color its participants chose.
                .setNeutralButton("Reset to chat theme", (d,i) -> {
                    themes.edit().remove(thread).apply();
                    refresh.run();
                })
                .setNegativeButton("Cancel", null).create());
    }

    @Override public void emoji(EditText input) {
        GridView grid = new GridView(activity);
        grid.setColumnWidth(dp(46));
        grid.setNumColumns(GridView.AUTO_FIT);
        grid.setPadding(dp(10), dp(8), dp(10), dp(8));
        grid.setAdapter(new BaseAdapter() {
            public int getCount() { return EMOJI.length; }
            public Object getItem(int i) { return EMOJI[i]; }
            public long getItemId(int i) { return i; }
            public View getView(int i, View recycled, android.view.ViewGroup parent) {
                TextView cell = recycled == null ? new TextView(activity) : (TextView)recycled;
                cell.setTextSize(26);
                cell.setHeight(dp(48));
                cell.setGravity(Gravity.CENTER);
                cell.setText(EMOJI[i]);
                return cell;
            }
        });
        AlertDialog picker = new AlertDialog.Builder(activity).setView(grid).setNegativeButton("Close",null).create();
        grid.setOnItemClickListener((parent, view, index, id) -> {
            int a = input.getSelectionStart(), b = input.getSelectionEnd();
            if (a < 0 || b < 0) a = b = input.length();
            input.getText().replace(Math.min(a,b),Math.max(a,b),EMOJI[index]);
            input.setSelection(Math.min(a,b) + EMOJI[index].length());
            picker.dismiss();
        });
        show(picker);
    }

    @Override public void avatar(TextView view, String thread) {
        bound.put(view,thread);
        Bitmap saved = cache.get(thread);
        if (saved != null) { paint(view,saved); return; }
        long session = handle();
        if (session == 0 || !loading.add(thread)) return;
        try {
            pictures.execute(() -> {
                Bitmap decoded = null;
                try {
                    if (session == handle()) {
                        byte[] data = NativeWebSession.mediaNative(session,thread,null);
                        if (data != null) decoded = round(data);
                    }
                } catch (RuntimeException ignored) { }
                Bitmap result = decoded;
                activity.runOnUiThread(() -> {
                    loading.remove(thread);
                    if (session != handle() || result == null) return;
                    cache.put(thread,result);
                    for (java.util.Map.Entry<TextView,String> entry : bound.entrySet()) {
                        if (thread.equals(entry.getValue())) paint(entry.getKey(),result);
                    }
                });
            });
        } catch (RejectedExecutionException full) { loading.remove(thread); }
    }

    private void paint(TextView view, Bitmap image) {
        view.setText("");
        view.setBackground(new BitmapDrawable(activity.getResources(),image));
    }

    static Bitmap sample(byte[] data, int edge) {
        BitmapFactory.Options o = new BitmapFactory.Options();
        o.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(data,0,data.length,o);
        if (o.outWidth <= 0 || o.outHeight <= 0 || o.outWidth > 32768 || o.outHeight > 32768) return null;
        o.inSampleSize = 1;
        while (Math.max(o.outWidth,o.outHeight)/o.inSampleSize > edge) o.inSampleSize *= 2;
        o.inJustDecodeBounds = false;
        return BitmapFactory.decodeByteArray(data,0,data.length,o);
    }

    private Bitmap round(byte[] data) {
        int size = Math.min(192,dp(56));
        Bitmap raw = sample(data,size*2);
        if (raw == null) return null;
        Bitmap out = Bitmap.createBitmap(size,size,Bitmap.Config.ARGB_8888);
        Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
        BitmapShader shader = new BitmapShader(raw,Shader.TileMode.CLAMP,Shader.TileMode.CLAMP);
        Matrix transform = new Matrix();
        float scale = (float)size/Math.min(raw.getWidth(),raw.getHeight());
        transform.setScale(scale,scale);
        transform.postTranslate((size-raw.getWidth()*scale)/2,(size-raw.getHeight()*scale)/2);
        shader.setLocalMatrix(transform);
        paint.setShader(shader);
        new Canvas(out).drawCircle(size/2f,size/2f,size/2f,paint);
        raw.recycle();
        return out;
    }

    @Override public void pick(String thread, NativeSendBar bar) {
        show(new AlertDialog.Builder(activity).setTitle("Attach to encrypted chat")
                .setItems(new String[]{"Photo or GIF", "Video (MP4)", "Sticker file (WebP)", "File", "Stickers"}, (d,which) -> {
                    if (which == 4) { stickers(thread, bar); return; }
                    String type = new String[]{"image/*","video/mp4","image/webp","*/*"}[which];
                    targetThread = thread;
                    target = bar;
                    asSticker = which == 2;
                    Intent pick = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType(type);
                    try { activity.startActivityForResult(pick, PICK); }
                    catch (RuntimeException unavailable) { target = null; note("No file picker available"); }
                }).setNegativeButton("Cancel", null).create());
    }

    /** Remembers a sticker the inbox just drew, for the tray. Cheap: a known sticker changes nothing. */
    @Override public void seen(NativeInbox.Message row) {
        if (disposed || row.kind != NativeInbox.KIND_STICKER || row.unsent) return;
        recents.record(row.threadId, row.id, row.timestampMs);
    }

    private void closeTray() {
        if (tray != null) tray.close();
        tray = null;
    }

    private void stickers(String thread, NativeSendBar bar) {
        closeTray();
        StickerTray opened = new StickerTray(activity, new StickerTray.Host() {
            public long handle() { return WebChatTools.this.handle(); }
            public void note(String text) { WebChatTools.this.note(text); }
            public void picked(StickerRecents.Entry entry, byte[] webp) { confirmSticker(thread, bar, webp); }
        });
        tray = opened;
        AlertDialog grid = opened.build(recents.list());
        grid.setOnDismissListener(d -> { if (tray == opened) closeTray(); if (dialog == grid) dialog = null; });
        show(grid);
    }

    private void confirmSticker(String thread, NativeSendBar bar, byte[] webp) {
        if (disposed || !bar.acceptsFile(thread)) { Arrays.fill(webp,(byte)0); return; }
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(webp,0,webp.length,bounds);
        NativeSendFlow.File file = new NativeSendFlow.File("sticker.webp","image/webp",webp,true,
                Math.max(0,bounds.outWidth),Math.max(0,bounds.outHeight),new byte[0]);
        ImageView image = new ImageView(activity);
        image.setAdjustViewBounds(true);
        image.setMaxHeight(dp(180));
        try {
            Drawable preview = Build.VERSION.SDK_INT >= 28 ? Animated.decode(webp) : null;
            if (preview == null) {
                Bitmap still = sample(webp,480);
                if (still != null) preview = new BitmapDrawable(activity.getResources(),still);
            }
            image.setImageDrawable(preview);
            if (preview instanceof Animatable) ((Animatable)preview).start();
        } catch (Exception ignored) { }
        AlertDialog choice = new AlertDialog.Builder(activity).setTitle("Send this sticker?").setView(image)
                .setNegativeButton("Cancel",null).setPositiveButton("Send", (d,w) -> {
                    if (!bar.sendFile(thread,file)) note("Sticker was not queued");
                }).create();
        choice.setOnDismissListener(d -> { Arrays.fill(webp,(byte)0); if (dialog == choice) dialog = null; });
        show(choice);
    }

    boolean result(int request, int code, Intent intent) {
        if (request != PICK && request != EXPORT) return false;
        Uri uri = code == Activity.RESULT_OK && intent != null ? intent.getData() : null;
        if (uri != null && !"content".equals(uri.getScheme())) uri = null;
        final Uri document = uri;
        if (request == EXPORT) {
            byte[] bytes = exporting;
            exporting = null;
            if (bytes != null && document != null) files.execute(() -> {
                try {
                    try (OutputStream out = activity.getContentResolver().openOutputStream(document,"wt")) {
                        if (out == null) throw new IOException();
                        out.write(bytes);
                    }
                    activity.runOnUiThread(() -> note("File saved"));
                } catch (Exception failed) { activity.runOnUiThread(() -> note("Could not save file")); }
            });
            return true;
        }
        NativeSendBar bar = target;
        target = null;
        boolean sticker = asSticker;
        String thread = targetThread;
        if (document != null && bar != null) files.execute(() -> prepare(document,bar,thread,sticker));
        return true;
    }

    private void prepare(Uri uri, NativeSendBar bar, String thread, boolean sticker) {
        try {
            String type = activity.getContentResolver().getType(uri);
            String mime = type == null ? "application/octet-stream" : type;
            if (sticker && !"image/webp".equals(mime)) throw new IOException();
            String title = "Attachment";
            try (Cursor c = activity.getContentResolver().query(uri,new String[]{OpenableColumns.DISPLAY_NAME},null,null,null)) {
                if (c != null && c.moveToFirst() && !c.isNull(0)) title = safeName(c.getString(0));
            }
            final byte[] raw;
            try (InputStream in = activity.getContentResolver().openInputStream(uri)) {
                if (in == null) throw new IOException();
                ByteArrayOutputStream out = new ByteArrayOutputStream();
                byte[] buf = new byte[32768];
                for (int n; (n = in.read(buf)) != -1;) {
                    if (out.size() + n > LIMIT) throw new IOException();
                    out.write(buf,0,n);
                }
                if (out.size() == 0) throw new IOException();
                raw = out.toByteArray();
            }
            // A GIF is sent the way Messenger's clients send one: a short looping MP4 flagged as a GIF.
            // Both conversion and the first frame run here, off the main thread; the original bytes are cleared.
            GifTranscoder.Result converted = null;
            if (!sticker && GifTranscoder.isGif(raw)) {
                activity.runOnUiThread(() -> note("Converting GIF…"));
                try { converted = GifTranscoder.transcode(activity,raw); }
                finally { Arrays.fill(raw,(byte)0); }
            }
            final boolean gif = converted != null;
            final String name = gif ? gifName(title) : title;
            final byte[] data = gif ? converted.mp4 : raw;
            if (gif) mime = "video/mp4";
            final Bitmap preview = gif ? converted.preview : mime.startsWith("image/") ? sample(data,480) : null;
            if (mime.startsWith("image/") && preview == null) throw new IOException();
            BitmapFactory.Options bounds = new BitmapFactory.Options();
            bounds.inJustDecodeBounds = true;
            byte[] thumbnail;
            if (gif) {
                bounds.outWidth = converted.width;
                bounds.outHeight = converted.height;
                thumbnail = converted.thumbnail;
            } else {
                if (preview != null) BitmapFactory.decodeByteArray(data,0,data.length,bounds);
                if ("video/mp4".equals(mime)) {
                    android.media.MediaMetadataRetriever meta = new android.media.MediaMetadataRetriever();
                    try {
                        meta.setDataSource(ChatPlayer.source(data));
                        bounds.outWidth = Integer.parseInt(meta.extractMetadata(android.media.MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH));
                        bounds.outHeight = Integer.parseInt(meta.extractMetadata(android.media.MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT));
                    } finally { meta.release(); }
                }
                ByteArrayOutputStream small = new ByteArrayOutputStream();
                if (preview != null) {
                    float factor = Math.min(1f,160f/Math.max(preview.getWidth(),preview.getHeight()));
                    Bitmap thumb = Bitmap.createScaledBitmap(preview,Math.max(1,Math.round(preview.getWidth()*factor)),
                            Math.max(1,Math.round(preview.getHeight()*factor)),true);
                    thumb.compress(Bitmap.CompressFormat.JPEG,65,small);
                }
                thumbnail = small.toByteArray();
            }
            // The GIF flag is explicit; the mime stays video/mp4 and is never used to infer it.
            NativeSendFlow.File file = new NativeSendFlow.File(name,mime,data,sticker,gif,
                    Math.max(0,bounds.outWidth),Math.max(0,bounds.outHeight),thumbnail);
            activity.runOnUiThread(() -> {
                if (disposed || !bar.acceptsFile(thread)) { Arrays.fill(data,(byte)0); return; }
                AlertDialog.Builder confirm = new AlertDialog.Builder(activity)
                        .setTitle(sticker ? "Send sticker?" : "Send attachment?")
                        .setMessage(name + " · " + android.text.format.Formatter.formatFileSize(activity,data.length)
                                + (gif ? "\nThe GIF is converted to a short looping video. Its first frame is shown."
                                        : "\nThe original file may include location or other metadata."));
                if (preview != null) {
                    ImageView image = new ImageView(activity);
                    image.setAdjustViewBounds(true);
                    image.setMaxHeight(dp(220));
                    image.setImageBitmap(preview);
                    confirm.setView(image);
                }
                AlertDialog choice = confirm.setNegativeButton("Cancel",null).setPositiveButton("Send", (d,w) -> {
                    if (!bar.sendFile(thread,file)) note("Attachment was not queued");
                }).create();
                choice.setOnDismissListener(d -> { Arrays.fill(data,(byte)0); Arrays.fill(file.thumbnail,(byte)0); if (dialog == choice) dialog = null; });
                show(choice);
            });
        } catch (GifTranscoder.Failure refused) {
            String reason = refused.getMessage();
            activity.runOnUiThread(() -> note(reason == null ? "Could not convert this GIF" : reason));
        } catch (Exception failed) {
            activity.runOnUiThread(() -> note("Choose a readable file up to 8 MiB"));
        }
    }

    /** "funny.gif" becomes "funny.mp4"; any other name just gets the new extension. */
    static String gifName(String title) {
        String base = title.replaceAll("(?i)\\.gif$", "");
        return safeName(base.equals("Attachment") ? "GIF" : base) + ".mp4";
    }

    private static String safeName(String value) {
        String clean = value.replaceAll("[\\p{Cc}\\p{Cf}/\\\\]", "").trim();
        if (clean.isEmpty()) return "Attachment";
        return clean.substring(0,clean.offsetByCodePoints(0,Math.min(120,clean.codePointCount(0,clean.length()))));
    }

    @Override public void openMedia(NativeInbox.Message row) {
        long session = handle();
        if (session == 0 || row.unsent) { note("Reconnect to open this attachment"); return; }
        AlertDialog waiting = new AlertDialog.Builder(activity).setMessage("Opening attachment…")
                .setNegativeButton("Cancel",null).create();
        show(waiting);
        files.execute(() -> {
            byte[] data = NativeWebSession.mediaNative(session,row.threadId,row.id);
            Drawable image = null;
            if (data != null && (row.kind == NativeInbox.KIND_IMAGE || row.kind == NativeInbox.KIND_STICKER
                    || (data.length > 6 && data[0] == 71 && data[1] == 73 && data[2] == 70))) {
                try {
                    if (Build.VERSION.SDK_INT >= 28) image = Animated.decode(data);
                    else {
                        Bitmap bitmap = sample(data,1600);
                        if (bitmap != null) image = new BitmapDrawable(activity.getResources(),bitmap);
                    }
                } catch (Exception ignored) { }
            }
            Drawable result = image;
            activity.runOnUiThread(() -> {
                if (disposed || !waiting.isShowing() || !activity.hasWindowFocus() && !waiting.getWindow().getDecorView().hasWindowFocus()) { waiting.dismiss(); return; }
                waiting.dismiss();
                if (data == null || session != handle()) {
                    note("Attachment unavailable, expired or over 8 MiB");
                    return;
                }
                present(row,data,result);
            });
        });
    }

    private void present(NativeInbox.Message row, byte[] data, Drawable image) {
        String title = image != null && row.kind == NativeInbox.KIND_VIDEO ? "GIF" : row.kind == NativeInbox.KIND_DOCUMENT ? safeName(row.body) : row.display().split("\\n",2)[0];
        AlertDialog.Builder builder = new AlertDialog.Builder(activity).setTitle(title)
                .setNegativeButton("Close",null).setPositiveButton("Save a copy", (d,w) -> {
                    exporting = data;
                    try {
                        activity.startActivityForResult(new Intent(Intent.ACTION_CREATE_DOCUMENT)
                                .addCategory(Intent.CATEGORY_OPENABLE).setType("application/octet-stream")
                                .putExtra(Intent.EXTRA_TITLE,title), EXPORT);
                    } catch (RuntimeException e) { exporting = null; note("Could not open file picker"); }
                });
        Runnable release = () -> {};
        if (image != null) {
            ImageView view = new ImageView(activity);
            view.setAdjustViewBounds(true);
            view.setMaxHeight(dp(480));
            view.setImageDrawable(image);
            builder.setView(view);
            if (image instanceof Animatable) {
                ((Animatable)image).start();
                release = () -> ((Animatable)image).stop();
            }
        } else if (row.kind == NativeInbox.KIND_VIDEO || row.kind == NativeInbox.KIND_AUDIO || row.kind == NativeInbox.KIND_VOICE) {
            ChatPlayer player = new ChatPlayer(activity,data,row.kind == NativeInbox.KIND_VIDEO);
            builder.setView(player);
            release = player::release;
        } else builder.setMessage(android.text.format.Formatter.formatFileSize(activity,data.length));
        AlertDialog viewer = builder.create();
        Runnable cleanup = release;
        playback = viewer;
        viewer.setOnDismissListener(d -> {
            cleanup.run();
            if (dialog == viewer) dialog = null;
            if (playback == viewer) playback = null;
        });
        show(viewer);
    }

    // Keep references to newer framework classes out of the API 26 path.
    private static final class Animated {
        static Drawable decode(byte[] data) throws IOException {
            return ImageDecoder.decodeDrawable(ImageDecoder.createSource(ByteBuffer.wrap(data)), (decoder,info,source) -> {
                int width = info.getSize().getWidth(), height = info.getSize().getHeight();
                if (width>32768 || height>32768) throw new IllegalArgumentException();
                int edge = Math.max(width,height);
                if (edge>1600) decoder.setTargetSampleSize((edge+1599)/1600);
            });
        }
    }
}
