package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.ImageDecoder;
import android.graphics.drawable.BitmapDrawable;
import android.media.MediaMetadataRetriever;
import android.net.Uri;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.widget.Toast;
import java.io.File;
import java.io.IOException;
import java.util.Arrays;
import java.util.List;
import java.util.TimeZone;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.function.Consumer;

/**
 * The photos, videos and files a person sent off, for the whole process: a turn of the phone or leaving the chat
 * stops none of them. {@link SendQueue} has the order, {@link MediaForms} what is done to each file.
 */
final class MediaSends implements SendQueue.World {
    /** The longest side of the picture a row shows meanwhile; what {@link ChatMedia} also keeps of a photo. */
    static final int ROW_EDGE = 720;
    private static final long TICK_MS = 200;
    private static final String KEPT = "sending-";

    private static MediaSends one;

    /** Main thread. */
    static MediaSends of(Context context) {
        if (one == null) one = new MediaSends(context.getApplicationContext());
        return one;
    }

    /** One picked file, and what was chosen for it. */
    static final class Item {
        final Uri uri;
        /** Said by whoever offered the file when its provider cannot say it, or null. */
        String title, mime;
        /** It must be a picture, sent under the type its own bytes show. */
        boolean picture;
        boolean sticker;
        /** Picked as a video to watch, so one that few phones can play is converted. */
        boolean asVideo;
        boolean hd = true, once;
        /** The photo with what was done to it in the editor, or null. */
        PhotoDraft draft;
        /** Runs once nothing more is read from {@link #uri}, or null. */
        Runnable release;
        /** What is known of it once it was looked at. */
        Look look;

        Item(Uri uri) { this.uri = uri; }

        void close() {
            if (draft != null) draft.release();
            draft = null;
            if (release != null) release.run();
            release = null;
        }

        /** What its row says it is. */
        NativeSendFlow.Thing thing(String type) {
            String mime = type == null ? "" : type;
            boolean video = mime.startsWith("video/");
            if (sticker) return NativeSendFlow.Thing.STICKER;
            if (once) return video ? NativeSendFlow.Thing.ONCE_VIDEO : NativeSendFlow.Thing.ONCE_PHOTO;
            return "image/gif".equals(mime) ? NativeSendFlow.Thing.GIF : video ? NativeSendFlow.Thing.VIDEO
                    : mime.startsWith("image/") ? NativeSendFlow.Thing.PHOTO
                    : mime.startsWith("audio/") ? NativeSendFlow.Thing.AUDIO : NativeSendFlow.Thing.FILE;
        }
    }

    /** What the preview shows of a file. */
    static final class Look {
        final String title, mime;
        final long size;
        final Bitmap picture;
        /** Of a video, else 0. */
        long millis;
        /** What it was read for: the longest side its picture may have. */
        int edge;
        boolean editable, large;
        /** Whether nothing is left to warn about. */
        boolean clean = true;

        Look(String title, String mime, long size, Bitmap picture) {
            this.title = title; this.mime = mime; this.size = size; this.picture = picture;
        }

        boolean video() { return mime.startsWith("video/"); }

        /** The same with a picture of at most this side. */
        Look within(int most) {
            int side = picture == null ? 0 : Math.max(picture.getWidth(), picture.getHeight());
            if (edge <= most) return this;
            Look small = new Look(title, mime, size, side <= most ? picture : Bitmap.createScaledBitmap(picture,
                    Math.max(1, picture.getWidth() * most / side), Math.max(1, picture.getHeight() * most / side), true));
            small.millis = millis;
            small.edge = side <= most ? edge : most;
            small.editable = editable;
            small.large = large;
            small.clean = clean;
            return small;
        }
    }

    private final Context context;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService makes = Executors.newSingleThreadExecutor(), looks = Executors.newSingleThreadExecutor();
    private final VideoFlow videos;
    private final SendQueue queue = new SendQueue(this);
    private final Runnable tick = this::tick;

    private MediaSends(Context context) {
        this.context = context;
        videos = new VideoFlow(context);
        // What a camera wrote for a process that is gone.
        looks.execute(() -> {
            File[] left = context.getCacheDir().listFiles((folder, name) -> name.startsWith(KEPT));
            if (left != null) for (File file : left) if (file.lastModified() < STARTED) file.delete();
        });
    }

    private static final long STARTED = System.currentTimeMillis();

    private void tick() {
        queue.step();
        if (queue.busy()) main.postDelayed(tick, TICK_MS);
    }

    // ---- sending --------------------------------------------------------------------------------------

    /**
     * Sends these off into the open chat, in order. Their rows are there when this returns, with the words none of
     * them could carry. Null when the chat takes nothing now; the items are then still the caller's.
     *
     * @param caption goes with the first that can carry one
     * @param pictures small ones to show at once, by item, or null
     */
    String send(NativeSendBar bar, String thread, List<Item> items, String caption, List<Bitmap> pictures) {
        boolean encrypted = bar.encrypted();
        String words = caption;
        boolean any = false;
        List<Item> together = together(items, encrypted, !caption.isEmpty() || bar.replies());
        String set = java.util.UUID.randomUUID().toString().toUpperCase(java.util.Locale.ROOT);
        for (int i = 0; i < items.size(); i++) {
            Item item = items.get(i);
            Look look = item.look;
            String type = look != null ? look.mime : type(item);
            boolean takes = !item.sticker && !item.once && NativeSendFlow.File.supportsCaption(
                    type.startsWith("video/") ? VideoRules.MP4 : type);
            String mine = takes ? words : "";
            if (takes) words = "";
            Bitmap small = look != null && look.picture != null ? look.picture
                    : pictures != null && i < pictures.size() ? pictures.get(i) : null;
            boolean slow = type.startsWith("video/");
            NativeSendFlow.Waiting row = bar.make(thread, item.thing(type), mine, item.once ? null : drawn(small),
                    queue, slow, new Making(item, encrypted, mine,
                            together.contains(item) ? set + " " + together.size() + " " + together.indexOf(item) : null));
            if (row == null) {
                if (!any) return null;
                item.close();
                continue;
            }
            any = true;
            // A sharper one than the gallery had.
            if (!item.once && look == null && (type.startsWith("image/") || slow))
                look(item, ROW_EDGE, found -> queue.show(item, drawn(found.picture)));
        }
        main.removeCallbacks(tick);
        tick();
        return words;
    }

    /** Sends one file that is ready, as a voice note is, and keeps it until it has gone. False when the chat takes nothing. */
    boolean send(NativeSendBar bar, String thread, NativeSendFlow.File file) {
        byte[] kept = file.bytes.clone();
        NativeSendFlow.Waiting row = bar.make(thread, NativeSendFlow.thing(file), "", null, queue, false, new SendQueue.Maker() {
            @Override public void make(LargeAttachment.Watch watch,
                    java.util.function.BiConsumer<NativeSendFlow.File, String> done) {
                done.accept(new NativeSendFlow.File(file.name, file.mime, kept.clone(), file.sticker, file.gif,
                        file.voiceNote, file.width, file.height, file.thumbnail), null);
            }
            @Override public void close() { java.util.Arrays.fill(kept, (byte) 0); }
            @Override public Object source() { return kept; }
        });
        if (row == null) return false;
        main.removeCallbacks(tick);
        tick();
        return true;
    }

    /**
     * The photos and videos that readers see as one, as from Messenger. In an encrypted chat the one that takes
     * the words or the answer stands on its own; in any other they are one message, words and all.
     */
    private List<Item> together(List<Item> items, boolean encrypted, boolean worded) {
        List<Item> found = new java.util.ArrayList<>();
        for (Item item : items) {
            String type = item.look != null ? item.look.mime : type(item);
            boolean seen = !item.sticker && !item.once && (type.startsWith("image/") || type.startsWith("video/"));
            if (!seen) continue;
            if (worded && encrypted) worded = false;
            else found.add(item);
        }
        return found.size() > 1 ? found : java.util.Collections.emptyList();
    }

    private BitmapDrawable drawn(Bitmap picture) {
        if (picture == null) return null;
        int edge = Math.max(picture.getWidth(), picture.getHeight());
        Bitmap small = edge <= ROW_EDGE ? picture : Bitmap.createScaledBitmap(picture,
                Math.max(1, picture.getWidth() * ROW_EDGE / edge), Math.max(1, picture.getHeight() * ROW_EDGE / edge), true);
        BitmapDrawable made = new BitmapDrawable(context.getResources(), small);
        // As large as its pixels, whatever the screen's density.
        made.setTargetDensity(small.getDensity());
        return made;
    }

    private String type(Item item) {
        if (item.mime != null) return item.mime;
        String said = context.getContentResolver().getType(item.uri);
        return ShareInput.mime(said, null);
    }

    /** One file being made ready, again when it is tried again. */
    private final class Making implements SendQueue.Maker {
        private final Item item;
        private final boolean encrypted;
        private final String caption, set;

        Making(Item item, boolean encrypted, String caption, String set) {
            this.item = item; this.encrypted = encrypted; this.caption = caption; this.set = set;
        }

        @Override public Object source() { return item; }

        @Override public String set() { return set; }

        @Override public boolean joined() { return !encrypted; }

        @Override public void make(LargeAttachment.Watch watch,
                java.util.function.BiConsumer<NativeSendFlow.File, String> done) {
            makes.execute(() -> {
                NativeSendFlow.File made = null;
                String why = null;
                try {
                    made = MediaSends.this.make(item, encrypted, watch);
                    NativeSendFlow.File whole = item.once ? made.once() : made.withCaption(caption);
                    if (whole == null) wipe(made);
                    made = whole == null || set == null ? whole : whole.among(set);
                } catch (GifTranscoder.Failure refused) {
                    why = refused.getMessage() == null ? "Could not convert this GIF" : refused.getMessage();
                } catch (Exception | LinkageError | OutOfMemoryError failed) {
                    why = VideoFlow.refusal(failed, LargeAttachment.limit(encrypted));
                }
                NativeSendFlow.File file = made;
                String said = why;
                main.post(() -> done.accept(file, said));
            });
        }

        @Override public void close() { item.close(); }
    }

    /** Worker only. The form of one file its chat takes. */
    private NativeSendFlow.File make(Item item, boolean encrypted, LargeAttachment.Watch watch) throws Exception {
        if (item.draft != null) return edited(item, encrypted);
        long limit = LargeAttachment.limit(encrypted);
        MediaForms.Described file = described(item);
        if (item.sticker) {
            MediaForms.Opened read = MediaForms.open(context, item.uri, item.mime);
            if (!"image/webp".equals(read.mime) || !StickerTray.isWebp(read.raw)) {
                Arrays.fill(read.raw, (byte) 0);
                throw new VideoRules.Refused("Choose a WebP picture up to 8 MB");
            }
            return MediaForms.encode(context, read.raw, read.title, read.mime, encrypted, true, false).file;
        }
        if (videos.wants(item.uri, file, encrypted, item.asVideo)) return video(item, file, encrypted, watch);
        if (encrypted && file.mime.startsWith("audio/")) {
            NativeSendFlow.File heard = SoundNote.make(context, file.title, into -> into.setDataSource(context, item.uri, null), watch);
            if (heard != null) return heard;
        }
        if (file.size > AttachmentInput.LIMIT) {
            LargePick pick = MediaForms.readLarge(context, item.uri, file, LargePick.readable(file.mime, limit),
                    encrypted, watch);
            return pick.picture == null ? MediaForms.diskForm(pick.name, pick.mime, pick.held, encrypted)
                    : photo(new MediaForms.Opened(pick.name, pick.mime, pick.picture, true), item.hd, encrypted);
        }
        return photo(item.picture ? MediaForms.picture(context, item.uri)
                : MediaForms.open(context, item.uri, item.mime), item.hd, encrypted);
    }

    private MediaForms.Described described(Item item) {
        MediaForms.Described said = MediaForms.describe(context, item.uri, item.mime);
        return item.title == null ? said : new MediaForms.Described(item.title, said.mime,
                said.size >= 0 ? said.size : "file".equals(item.uri.getScheme()) ? new File(item.uri.getPath()).length() : -1);
    }

    /** Takes {@code read} over. A photo asked for smaller is never sent whole instead. */
    private NativeSendFlow.File photo(MediaForms.Opened read, boolean hd, boolean encrypted) throws Exception {
        NativeSendFlow.File made = null;
        boolean whole = false;
        try {
            made = MediaForms.encode(context, read.raw, read.title, read.mime, encrypted, false, false).file;
            whole = hd || !PhotoQuality.offered(made);
            return whole ? made : MediaForms.standardPhoto(context, read.raw, read.title, read.mime, encrypted);
        } finally {
            if (made == null || !whole || made.bytes != read.raw) Arrays.fill(read.raw, (byte) 0);
        }
    }

    private NativeSendFlow.File edited(Item item, boolean encrypted) throws Exception {
        PhotoDraft draft = item.draft;
        byte[] file = draft.copy();
        if (file == null) throw new IOException("Gone");
        if (!draft.changed())
            return photo(new MediaForms.Opened(draft.title, draft.type, file, draft.clean), item.hd, encrypted);
        PhotoRender.Made drawn;
        try { drawn = PhotoRender.render(file, draft.type, draft.edit); }
        finally { Arrays.fill(file, (byte) 0); }
        if (drawn == null) throw new VideoRules.Refused("This photo is over 8 MB once edited");
        return photo(MediaForms.cleaned(PhotoEdit.name(draft.title, drawn.type), drawn.type, drawn.bytes), item.hd,
                encrypted);
    }

    private NativeSendFlow.File video(Item item, MediaForms.Described file, boolean encrypted,
            LargeAttachment.Watch watch) throws IOException {
        long limit = LargeAttachment.limit(encrypted);
        try (VideoInput input = videos.open(item.uri, file.size, watch)) {
            try {
                VideoMaker.Result made = videos.convert(input, limit, encrypted, watch);
                return MediaForms.diskForm(VideoRules.name(file.title), VideoRules.MP4, made.data, encrypted);
            } catch (IOException | RuntimeException failed) {
                // Nobody else has a recording, so one that cannot be sent is not thrown away.
                if (!watch.cancelled() && taken(item) && ViewerActions.gallerySupported()
                        && ViewerActions.saveToGallery(context.getContentResolver(), input::writeTo,
                                AttachmentExport.of("Video.mp4", VideoRules.MP4)
                                        .galleryName(System.currentTimeMillis(), TimeZone.getDefault()), VideoRules.MP4)) {
                    String why = VideoFlow.refusal(failed, limit);
                    throw new VideoRules.Refused((why == null ? VideoRules.FAILED : why)
                            + ". The recording is in your gallery");
                }
                throw failed;
            }
        }
    }

    // ---- waiting above the message box ----------------------------------------------------------------

    /** What was picked for a chat and not sent yet, by account and chat. In memory only, like the grants to read it. */
    private final java.util.Map<String, List<Item>> held = new java.util.HashMap<>();

    /** The chat's own list, to add to and take out of. */
    List<Item> held(String account, String thread) {
        return held.computeIfAbsent(account + "\n" + thread, chat -> new java.util.ArrayList<>());
    }

    /** Whether a photo or file is on its way. Main thread. */
    static boolean busy() { return one != null && one.queue.busy(); }

    /** The account signed out: nothing of it stays. */
    static void forget() {
        if (one == null) return;
        for (List<Item> items : one.held.values()) for (Item item : items) item.close();
        one.held.clear();
        one.queue.step();
    }

    // ---- the camera's file ---------------------------------------------------------------------------

    /**
     * What the camera wrote, under a name of its own, so that the next picture can be taken while this one is sent.
     * Null when there is nothing.
     */
    static Item taken(Context context, Uri capture) {
        File from = CaptureProvider.file(context, capture);
        if (from == null || from.length() <= 0) return null;
        boolean video = from.getName().endsWith(".mp4");
        File kept = new File(context.getCacheDir(), KEPT + System.nanoTime() + (video ? ".mp4" : ".jpg"));
        if (!from.renameTo(kept)) return null;
        Item item = new Item(Uri.fromFile(kept));
        item.title = from.getName();
        item.mime = CameraCapture.mimeFor(video);
        item.asVideo = video;
        item.release = kept::delete;
        return item;
    }

    /**
     * A file this app put on the clipboard, copied again so that the next Copy does not take it away from the
     * message. Worker only.
     */
    static Item pasted(Context context, ShareOut.Live copied) throws IOException {
        File kept = new File(context.getCacheDir(), KEPT + System.nanoTime());
        boolean whole = false;
        try (java.io.InputStream in = new java.io.FileInputStream(copied.file);
                java.io.OutputStream out = new java.io.FileOutputStream(kept)) {
            byte[] piece = new byte[1 << 16];
            for (int n; (n = in.read(piece)) > 0; ) out.write(piece, 0, n);
            whole = true;
        } finally { if (!whole) kept.delete(); }
        Item item = new Item(Uri.fromFile(kept));
        item.title = copied.name;
        item.mime = copied.mime;
        item.release = kept::delete;
        return item;
    }

    private static boolean taken(Item item) { return "file".equals(item.uri.getScheme()); }

    // ---- looking -------------------------------------------------------------------------------------

    /** Reads what the preview shows of a file. {@code done} runs on the main thread. */
    void look(Item item, int edge, Consumer<Look> done) {
        looks.execute(() -> {
            Look found = null;
            try { found = look(item, edge); }
            catch (Exception | LinkageError | OutOfMemoryError unreadable) {
                // Its name at least. Why it cannot be read is said when it is sent.
                found = new Look(item.title == null ? "File" : item.title, item.mime == null ? "" : item.mime, 0, null);
            }
            Look look = found;
            if (look != null) look.edge = edge;
            if (look != null) main.post(() -> {
                // An edited photo has a picture of its own.
                if (item.draft == null && (item.look == null || item.look.edge < edge)) item.look = look;
                done.accept(look);
            });
        });
    }

    private Look look(Item item, int edge) throws IOException {
        MediaForms.Described file = described(item);
        if (VideoRules.isVideo(file.mime, file.title)) return film(item, file, edge);
        if (!file.mime.startsWith("image/") && !item.picture) return new Look(file.title, file.mime, file.size, null);
        if (file.size > AttachmentInput.LIMIT) {
            Look large = new Look(file.title, file.mime, file.size, large(item.uri, edge));
            large.large = true;
            return large;
        }
        MediaForms.Opened read = item.picture ? MediaForms.picture(context, item.uri)
                : MediaForms.open(context, item.uri, item.mime);
        try {
            Look look = new Look(read.title, read.mime, read.raw.length, WebChatTools.sample(read.raw, edge));
            int[] size = PhotoRender.size(read.raw);
            look.clean = read.clean;
            look.editable = !item.sticker && PhotoEdit.editable(read.mime, read.raw);
            look.large = look.editable && size != null && Math.max(size[0], size[1]) > PhotoQuality.EDGE;
            return look;
        } finally { Arrays.fill(read.raw, (byte) 0); }
    }

    /** A picture over the memory bound, decoded small as it is read. */
    private Bitmap large(Uri uri, int edge) {
        if (Build.VERSION.SDK_INT < 28) return null;
        try {
            return ImageDecoder.decodeBitmap(ImageDecoder.createSource(context.getContentResolver(), uri),
                    (decoder, info, source) -> {
                        int most = Math.max(info.getSize().getWidth(), info.getSize().getHeight());
                        decoder.setTargetSampleSize(Math.max(1, most / edge));
                        decoder.setAllocator(ImageDecoder.ALLOCATOR_SOFTWARE);
                    });
        } catch (IOException | RuntimeException unreadable) { return null; }
    }

    private Look film(Item item, MediaForms.Described file, int edge) throws IOException {
        MediaMetadataRetriever meta = new MediaMetadataRetriever();
        try {
            meta.setDataSource(context, item.uri);
            Bitmap first = Build.VERSION.SDK_INT >= 27
                    ? meta.getScaledFrameAtTime(0, MediaMetadataRetriever.OPTION_CLOSEST_SYNC, edge, edge)
                    : MediaForms.videoPreview(meta, small(meta, MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH),
                            small(meta, MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT));
            Look look = new Look(file.title, "video/mp4".equals(file.mime) || file.mime.startsWith("video/")
                    ? file.mime : VideoRules.MP4, file.size, first);
            String long_ = meta.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION);
            look.millis = long_ == null ? 0 : Long.parseLong(long_);
            return look;
        } catch (RuntimeException unreadable) {
            return new Look(file.title, VideoRules.MP4, file.size, null);
        } finally {
            try { meta.release(); }
            catch (Exception ignored) { /* Android 10 and later declare it. */ }
        }
    }

    private static int small(MediaMetadataRetriever meta, int key) {
        String said = meta.extractMetadata(key);
        return said == null ? Integer.MAX_VALUE : Integer.parseInt(said);
    }

    /** The photo for the editor, on the main thread, or null when it cannot be edited. */
    void draft(Item item, String thread, Consumer<PhotoDraft> done) {
        looks.execute(() -> {
            PhotoDraft made = null;
            try {
                MediaForms.Opened read = item.picture ? MediaForms.picture(context, item.uri)
                        : MediaForms.open(context, item.uri, item.mime);
                // The draft wipes it.
                if (PhotoEdit.editable(read.mime, read.raw))
                    made = new PhotoDraft(thread, read.title, read.mime, read.clean, read.raw);
                else Arrays.fill(read.raw, (byte) 0);
            } catch (IOException | RuntimeException | OutOfMemoryError unreadable) { /* Told as null. */ }
            PhotoDraft draft = made;
            main.post(() -> done.accept(draft));
        });
    }

    /** An edited photo for the preview, on the main thread; not when it could not be drawn. */
    void redraw(PhotoDraft draft, int edge, Consumer<Bitmap> done) {
        byte[] file = draft.copy();
        if (file == null) return;
        PhotoEdit steps = null;
        if (draft.changed()) {
            steps = new PhotoEdit(draft.edit.width, draft.edit.height);
            steps.restore(draft.edit.snapshot());
        }
        PhotoEdit drawing = steps;
        looks.execute(() -> {
            Bitmap made = null;
            try {
                PhotoRender.Made drawn = drawing == null ? null : PhotoRender.render(file, draft.type, drawing);
                if (drawing == null || drawn != null) made = WebChatTools.sample(drawn == null ? file : drawn.bytes, edge);
            } catch (IOException | RuntimeException | OutOfMemoryError failed) { /* The old picture stays. */ }
            finally { Arrays.fill(file, (byte) 0); }
            Bitmap picture = made;
            if (picture != null) main.post(() -> done.accept(picture));
        });
    }

    // ---- the queue's world ---------------------------------------------------------------------------

    @Override public long[] uploaded(long request) {
        return NativeMedia.uploadProgress(MessengerSyncState.get().handle, request);
    }

    @Override public void cancel(long request) { NativeMedia.cancelUpload(MessengerSyncState.get().handle, request); }

    @Override public void settle(String set, boolean send) {
        NativeMedia.settleSetNative(MessengerSyncState.get().handle, set, send);
    }

    @Override public void wipe(NativeSendFlow.File file) { WebChatTools.wipe(file); }

    @Override public void say(String words) { Toast.makeText(context, words, Toast.LENGTH_LONG).show(); }

    @Override public boolean signingOut() { return MessengerSyncState.signingOut; }
}
