package org.messengpui.nativeapp;

import android.app.Activity;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.text.format.Formatter;
import java.io.IOException;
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
                    if (mine != null) file = MediaForms.diskForm(VideoRules.name(video.as.name), VideoRules.MP4, mine,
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
