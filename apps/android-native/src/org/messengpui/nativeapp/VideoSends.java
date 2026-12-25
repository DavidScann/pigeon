package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.graphics.Bitmap;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.text.format.Formatter;
import java.io.IOException;
import java.util.Arrays;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;

/**
 * What a chat screen does with a video that is not sent as it is: one picked or recorded, one of several, and one
 * shared in or forwarded to several chats. The question, the boxes and the sending are those of
 * {@link WebChatTools}; here is only what is different about a video. Every one is made before the question that
 * offers it, or, for several chats, said in the question before it is made.
 */
final class VideoSends {
    private final Activity activity;
    private final WebChatTools tools;
    final VideoFlow flow;
    private final Handler main = new Handler(Looper.getMainLooper());

    VideoSends(Activity activity, WebChatTools tools) {
        this.activity = activity;
        this.tools = tools;
        flow = new VideoFlow(activity);
    }

    /** Off the main thread. Whether this file, for a chat of this kind, is converted. */
    boolean wants(Uri uri, String mime, String name, long stated, boolean encrypted, boolean asVideo) {
        return VideoRules.wants(mime, name, flow.size(uri, mime, name, stated), LargeAttachment.limit(encrypted),
                asVideo);
    }

    /** Ends a conversion whose chat was left, or whose account is signing out. Main thread. */
    private void whileWanted(LargeAttachment.Watch watch, BooleanSupplier wanted) {
        main.postDelayed(new Runnable() {
            @Override public void run() {
                if (!tools.preparing(watch)) return;
                if (MessengerSyncState.signingOut || !wanted.getAsBoolean()) watch.cancel();
                else main.postDelayed(this, 200);
            }
        }, 200);
    }

    // ---- one, picked or recorded -----------------------------------------------------------------

    /**
     * Worker only. Converts with the box up, then asks.
     *
     * <p>A source that can be read where it lies is opened at once and {@code after} run: every recording goes to the
     * same file, so the next one must not be written over what is still being converted.
     *
     * @param after runs once nothing more is read from {@code uri}
     */
    void one(Uri uri, String name, long stated, NativeSendBar bar, String thread, long opened, boolean encrypted,
            Runnable after) {
        VideoInput early = flow.inPlace(uri);
        if (early != null) after.run();
        Runnable rest = early == null ? after : () -> {};
        activity.runOnUiThread(() -> box(early, uri, name, stated, bar, thread, opened, encrypted, rest));
    }

    /** Main thread. Takes {@code early} over, the source when it is open already. */
    private void box(VideoInput early, Uri uri, String name, long stated, NativeSendBar bar, String thread,
            long opened, boolean encrypted, Runnable after) {
        if (tools.gone()) {
            if (early != null) early.close();
            after.run();
            return;
        }
        LargeAttachment.Watch watch = tools.preparingBox();
        whileWanted(watch, () -> bar.generation() == opened);
        long limit = LargeAttachment.limit(encrypted);
        if (!flow.execute(() -> {
            NativeSendFlow.File file = null;
            Bitmap[] preview = new Bitmap[1];
            String said = null, refusal = null;
            VideoInput input = null;
            try {
                input = early != null ? early : flow.open(uri, stated, watch);
                VideoMaker.Result made = flow.convert(input, limit, encrypted, watch);
                // One that was only in another format may weigh as much as before.
                boolean sameSize = made.data.length() > input.length() * 0.9;
                said = VideoRules.said(made.repacked || sameSize, made.width, made.height, input.length());
                file = tools.diskForm(VideoRules.name(name), VideoRules.MP4, made.data, encrypted, preview);
            } catch (Exception | LinkageError | OutOfMemoryError failed) {
                refusal = VideoFlow.refusal(failed, limit);
            }
            // Nobody else has a recording, so one that cannot be sent is offered to the phone.
            VideoInput lost = refusal != null && input != null && !watch.cancelled() && CaptureProvider.owns(uri)
                    && ViewerActions.gallerySupported() ? input : null;
            if (input != null && lost == null) input.close();
            after.run();
            NativeSendFlow.File ready = file;
            String line = said, why = refusal;
            activity.runOnUiThread(() -> {
                tools.prepared(watch);
                Runnable drop = () -> WebChatTools.wipe(ready);
                if (ready == null || watch.cancelled()) {
                    drop.run();
                    if (lost != null) rescue(lost, why);
                    else if (why != null && !watch.cancelled()) tools.note(why);
                    return;
                }
                tools.whenFree(bar, thread, opened, () -> tools.confirmLarge(ready, preview[0], true, bar, thread,
                        opened, encrypted, line), drop);
            });
        })) {
            tools.prepared(watch);
            if (early != null) early.close();
            after.run();
        }
    }

    /** Main thread. A recording that cannot be sent: kept in the gallery, or thrown away. Takes it over. */
    private void rescue(VideoInput recording, String why) {
        if (tools.gone() || MessengerSyncState.signingOut) {
            tools.later(recording::close);
            return;
        }
        String name = AttachmentExport.of("Video.mp4", VideoRules.MP4).galleryName(System.currentTimeMillis(),
                java.util.TimeZone.getDefault());
        boolean[] kept = {false};
        AlertDialog question = new ChatQuestion(activity).setTitle("Save this recording?")
                .setMessage(why + ". You can save it to this phone instead.")
                .setNegativeButton("Discard", null)
                .setPositiveButton("Save", (dialog, which) -> {
                    kept[0] = flow.execute(() -> {
                        boolean saved;
                        try {
                            saved = ViewerActions.saveToGallery(activity.getContentResolver(), recording::writeTo,
                                    name, VideoRules.MP4);
                        } finally { recording.close(); }
                        activity.runOnUiThread(() -> tools.note(saved ? "Saved to gallery" : "Could not save to gallery"));
                    });
                }).create();
        question.setCanceledOnTouchOutside(false);
        question.setOnDismissListener(gone -> { if (!kept[0]) tools.later(recording::close); });
        question.show();
    }

    // ---- one of several --------------------------------------------------------------------------

    /**
     * Off the main thread. The line of a confirm for several files about a video that will be converted at its
     * turn, or words why it never can be. {@code preview} gets its first picture.
     */
    String expected(Uri uri, long stated, boolean encrypted, LargeAttachment.Watch watch, Bitmap[] preview)
            throws IOException {
        LargeAttachment.Watch quiet = watch == null ? new LargeAttachment.Watch() : watch;
        try (VideoInput input = flow.open(uri, stated, quiet)) {
            VideoRules.Facts facts = flow.facts(input, quiet);
            String said = VideoRules.expected(facts, VideoRules.plan(facts, LargeAttachment.limit(encrypted),
                    VideoFlow.toneMaps()).get(0), input.length(), LargeAttachment.limit(encrypted));
            preview[0] = new AndroidVideo(input).preview();
            return said;
        }
    }

    /** Main thread. Converts a video at its turn in a batch. {@code done} gets the file, or null and why. */
    void turn(Uri uri, String name, long stated, boolean encrypted, LargeAttachment.Watch watch,
            java.util.function.BiConsumer<NativeSendFlow.File, String> done) {
        long limit = LargeAttachment.limit(encrypted);
        if (!flow.execute(() -> {
            NativeSendFlow.File file = null;
            String refusal = null;
            try (VideoInput input = flow.open(uri, stated, watch)) {
                VideoMaker.Result made = flow.convert(input, limit, encrypted, watch);
                file = tools.diskForm(VideoRules.name(name), VideoRules.MP4, made.data, encrypted, null);
            } catch (Exception | LinkageError | OutOfMemoryError failed) {
                refusal = VideoFlow.refusal(failed, limit);
                if (refusal == null) refusal = "Cancelled";
            }
            NativeSendFlow.File ready = file;
            String why = refusal;
            activity.runOnUiThread(() -> done.accept(ready, why));
        })) done.accept(null, null);
    }

    // ---- to several chats ------------------------------------------------------------------------

    /** A video that is offered to several chats, with what each kind of chat is given. */
    static final class Offered {
        final AttachmentExport as;
        final VideoShare share;
        /** Whether the file as it is has nothing to warn about. */
        boolean clean = true;
        private final VideoInput input;
        /** The file as it is, for the chats that take it, or null. */
        private final MediaData held;
        /** The conversion that is running, if any. Main thread. */
        private LargeAttachment.Watch watch;

        private Offered(AttachmentExport as, VideoShare share, VideoInput input, MediaData held) {
            this.as = as;
            this.share = share;
            this.input = input;
            this.held = held;
        }

        /** Gives up what runs and lets everything go. After the files made from it. */
        void release() {
            share.release();
            input.close();
            if (held != null) held.release();
        }

        /** Main thread. */
        void cancel() { if (watch != null) watch.cancel(); }
    }

    /**
     * Off the main thread. Reads what a shared or forwarded video is. Takes {@code held} over: the file itself,
     * when it was copied or received, for the chats that take it as it is.
     *
     * @param uri read where it lies, when {@code held} is null
     * @param name as picked
     */
    Offered offered(Uri uri, String name, String mime, long stated, MediaData held, LargeAttachment.Watch watch)
            throws IOException {
        VideoInput input = null;
        boolean made = false;
        try {
            input = held != null ? VideoInput.of(held) : flow.open(uri, stated, watch);
            VideoRules.Facts facts = null;
            try { facts = flow.facts(input, watch); }
            catch (LargeAttachment.Cancelled given) { throw given; }
            catch (IOException unreadable) {
                // One that is held still goes to the chats it fits.
                if (held == null) throw unreadable;
            }
            long original = held != null ? held.length() : input.length();
            Offered offered = new Offered(AttachmentExport.of(name, mime),
                    new VideoShare(facts, original, held != null, VideoFlow.toneMaps()), input, held);
            made = true;
            return offered;
        } finally {
            if (!made) {
                if (input != null) input.close();
                if (held != null) held.release();
            }
        }
    }

    /**
     * Main thread. What a chat of this kind gets; the caller lets go of it. {@code done} gets null when it cannot
     * be made, after saying why.
     */
    void form(Offered video, boolean encrypted, Consumer<NativeSendFlow.File> done) {
        boolean asItIs = video.share.asItIs(encrypted);
        LargeAttachment.Watch watch = asItIs ? null : tools.preparingBox();
        video.watch = watch;
        if (!flow.execute(() -> {
            NativeSendFlow.File file = null;
            String refusal = null;
            try {
                if (asItIs) file = tools.heldForm(video.as, video.held, encrypted);
                else {
                    VideoMaker.Result made = video.share.make(encrypted,
                            limit -> flow.convert(video.input, limit, encrypted, watch));
                    MediaData mine = made == null ? null : made.data.share();
                    if (mine != null) file = tools.diskForm(VideoRules.name(video.as.name), VideoRules.MP4, mine,
                            encrypted, null);
                }
            } catch (Exception | LinkageError | OutOfMemoryError failed) {
                refusal = VideoFlow.refusal(failed, LargeAttachment.limit(encrypted));
            }
            NativeSendFlow.File ready = file;
            String why = refusal;
            activity.runOnUiThread(() -> {
                if (watch != null) tools.prepared(watch);
                if (why != null && watch != null && !watch.cancelled()) tools.note(why);
                done.accept(ready);
            });
        })) {
            if (watch != null) tools.prepared(watch);
            done.accept(null);
        }
    }

    /** Main thread. The forward or share sheet for one video. Takes {@code video} over. */
    void offer(ForwardFlow.Original from, Offered video, String caption, String warning, Runnable closed, Runnable released) {
        NativeSendFlow.File[] made = new NativeSendFlow.File[2];
        ForwardFlow.Files forms = (index, route, done) -> {
            boolean encrypted = route == NativeSendFlow.Kind.ENCRYPTED;
            int slot = encrypted ? 1 : 0;
            if (made[slot] != null) done.accept(made[slot]);
            else form(video, encrypted, file -> done.accept(made[slot] = file));
        };
        // The original may carry its place; one that is made carries none.
        boolean original = video.share.asItIs(false) || video.share.asItIs(true);
        String said = video.share.said();
        String note = joined(original ? warning : null, said);
        String label = video.as.name + " \u00b7 " + Formatter.formatFileSize(activity, video.share.original());
        tools.showForward(from, label, null, null, WebChatTools.within(forms,
                (index, encrypted) -> video.share.cannot(encrypted)), 1, caption, note, closed, () -> {
            video.cancel();
            tools.later(() -> {
                for (NativeSendFlow.File file : made) WebChatTools.wipe(file);
                video.release();
            });
            released.run();
        });
    }

    private static String joined(String first, String second) {
        return first == null ? second : second == null ? first : first + " " + second;
    }

    /** Signing out, or the screen going away: the boxes' watches are cancelled by their owner. */
    void dispose() { flow.shutdown(); }
}
