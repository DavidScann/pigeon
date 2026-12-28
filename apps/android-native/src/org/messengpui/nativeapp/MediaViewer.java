package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.Animatable;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.text.TextUtils;
import android.text.format.DateUtils;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.Window;
import android.view.WindowManager;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.PopupMenu;
import android.widget.ProgressBar;
import android.widget.TextView;
import android.widget.Toast;
import java.io.File;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.BooleanSupplier;

/**
 * A chat's photos, GIFs and videos full screen on black, one at a time, with the older and newer ones a swipe
 * away. {@link MediaAlbum} knows where it is and {@link MediaLoad} holds the single full file. Names and
 * content are never logged.
 */
final class MediaViewer {
    /** What the screen borrows from the chat. {@code parts}, {@code open}, {@code loop} and {@code picture} run on a worker. */
    interface Host {
        /** The running session, or 0. */
        long handle();
        long stamp(NativeInbox.Message row);
        <V extends ImageView & ChatMedia.Tile> boolean tile(V view, NativeInbox.Message row, long stamp);
        void drop(ImageView view);
        NativeWebSession.Part[] parts(long session, NativeInbox.Message row);
        /** The verified file, of any size, which the caller lets go of. Null when {@code transfer} says why. */
        MediaData open(long session, NativeInbox.Message row, long token, MediaTransfer transfer);
        /** A video that plays while it comes, or null when it can only be had whole. Blocks for its beginning. */
        default MediaPieces stream(long session, NativeInbox.Message row, long token) { return null; }
        boolean loop(long session, NativeInbox.Message row);
        Drawable picture(MediaData data, int edge);
        boolean canForward(NativeInbox.Message row);
        /** The next five leave {@code data} to the viewer, and take a share of what they keep. */
        void forward(NativeInbox.Message row, NativeWebSession.Part part, MediaData data, boolean loop);
        void share(NativeInbox.Message row, NativeWebSession.Part part, MediaData data, AttachmentExport copy);
        void copy(NativeInbox.Message row, NativeWebSession.Part part, MediaData data, AttachmentExport copy);
        void gallery(MediaData data, AttachmentExport copy);
        void export(NativeInbox.Message row, NativeWebSession.Part part, MediaData data, AttachmentExport copy);
        void showInChat(NativeInbox.Message row);
        /** Reply and React for this message, or null where it cannot be answered. */
        ViewerAnswer answer(NativeInbox.Message row);
        /** Shows the composer with the quote. The viewer is closed by now. */
        boolean reply(ViewerAnswer answer);
        /** Whether the list that named the messages not saved here is still open, so they can be checked. */
        default boolean listing() { return true; }
    }

    private static final String UNAVAILABLE = MediaProgress.refusal(MediaTransfer.FAILED);
    private static final String OFFLINE = "Reconnect to open this attachment";
    private static final long CHECK_MS = 200, RETRY_MS = 1_000;
    private static final int BAR = 0x99000000;

    /** The one file on screen, with everything made from it. */
    private static final class Shown implements MediaLoad.Resource {
        /** The message's photos and videos, when they were looked up. */
        List<NativeWebSession.Part> parts;
        NativeWebSession.Part part;
        long session;
        /** Null when nothing was fetched: offline, or several entries to choose from first. */
        MediaData data;
        /** In its place for a video that plays while it comes. The whole is only fetched to be saved or sent on. */
        MediaPieces pieces;
        Drawable image;
        boolean loop;
        /** Takes it off the screen. Main thread; null while it was never put there. */
        Runnable detach;
        /** Set when the phone turned: where the video goes on from, and how it and a GIF stood. */
        int position = -1;
        boolean playing, paused;

        @Override public void release() {
            if (detach != null) detach.run();
            detach = null;
            if (data != null) data.release();
            data = null;
            if (pieces != null) pieces.close();
            pieces = null;
            image = null;
        }
    }

    /** A small picture standing in for a full one. */
    private static final class Thumbnail extends ImageView implements ChatMedia.Tile {
        Thumbnail(Context context) {
            super(context);
            setScaleType(ScaleType.FIT_CENTER);
            setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        }
    }

    private final Activity activity;
    private final String account, path, thread;
    private final MediaAlbum album;
    private final Host host;
    private final Runnable closed;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService loads = Executors.newSingleThreadExecutor();
    private final ExecutorService reads = Executors.newSingleThreadExecutor();
    /** For the whole of a video, which other entries do not wait for. */
    private final ExecutorService bulk = Executors.newSingleThreadExecutor();
    private final MediaLoad<Shown> load = new MediaLoad<>(loads, main::post);
    private final ColorDrawable black = new ColorDrawable(Color.BLACK);
    private final Runnable changed = () -> main.post(this::later);
    private final Runnable check = this::verify;
    private final Runnable progress = this::progress;
    /** The download of the entry on screen, so that leaving it stops it. */
    private MediaTransfer transfer;
    /** The same while the whole of a video that plays is fetched, or null. */
    private MediaTransfer whole;
    /** The person asked for this entry, by tapping it or "Load". One swiped to was not asked for. */
    private boolean requested = true;
    private NativeInbox.Changes changes;
    private ChatManageFlow.Chat chat;
    private Dialog dialog;
    private MediaStage stage;
    private Thumbnail poster, olderThumbnail, newerThumbnail;
    private LinearLayout top, bottom, controls, waiting, choices;
    private HorizontalScrollView reactions;
    private TextView who, when, message, retry, stop, share, gallery, forward, reply, react;
    private ProgressBar spinner;
    private ChatPlayer player;
    private boolean done, bars = true;
    /** Made at the first zoom. */
    private ViewerSharpener sharpener;
    /** What the screen before a turn left behind, until the entry has been taken up again. */
    private ViewerKept kept;
    /** The GIF on screen was paused by the person. */
    private BooleanSupplier paused;
    /** The viewer itself opened another screen, so a pause is not the person leaving. */
    private boolean leaving;

    MediaViewer(Activity activity, String account, String thread, MediaAlbum album, Host host, Runnable closed) {
        this.activity = activity;
        this.account = account;
        this.thread = thread;
        this.album = album;
        this.host = host;
        this.closed = closed;
        this.path = new File(activity.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getPath();
    }

    private int dp(int n) { return Math.round(activity.getResources().getDisplayMetrics().density * n); }

    private TextView text(Context context, int size) {
        TextView view = new TextView(context);
        view.setTextSize(size);
        view.setTextColor(Color.WHITE);
        return view;
    }

    private TextView button(Context context, CharSequence value, int size, Runnable action) {
        TextView view = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        view.setText(value);
        view.setTextSize(size);
        view.setTextColor(Color.WHITE);
        view.setGravity(Gravity.CENTER);
        view.setFocusable(true);
        view.setMinimumWidth(dp(48));
        view.setMinimumHeight(dp(48));
        view.setMinWidth(dp(48));
        view.setMinHeight(dp(48));
        view.setOnClickListener(v -> action.run());
        return view;
    }

    void show() {
        dialog = new Dialog(activity, android.R.style.Theme_Material_NoActionBar);
        Context context = dialog.getContext();
        FrameLayout root = new FrameLayout(context) {
            @Override public boolean dispatchTouchEvent(MotionEvent event) {
                if (event.getActionMasked() == MotionEvent.ACTION_DOWN) leaving = false;
                return super.dispatchTouchEvent(event);
            }
        };
        root.setBackground(black);

        olderThumbnail = new Thumbnail(context);
        newerThumbnail = new Thumbnail(context);
        stage = new MediaStage(context, olderThumbnail, newerThumbnail, new MediaStage.Listener() {
            public void tapped() { toggleBars(); }
            public void touched() { if (sharpener != null) sharpener.touched(); }
            public void settled() { rested(); }
            public boolean has(int step) { return album.has(step); }
            public void dragStarted() {
                neighbour(olderThumbnail, ViewerMath.OLDER);
                neighbour(newerThumbnail, ViewerMath.NEWER);
            }
            public void dragEnded() {
                clear(olderThumbnail);
                clear(newerThumbnail);
            }
            public void turn(int step) {
                if (!done && album.step(step)) {
                    requested = false;
                    showCurrent(step);
                }
            }
            public void dismissed() { close(); }
            public void backdrop(float alpha) {
                black.setAlpha(Math.round(alpha * 255));
                if (top != null) {
                    top.setAlpha(alpha < 1 ? 0 : 1);
                    bottom.setAlpha(alpha < 1 ? 0 : 1);
                }
            }
        });
        poster = new Thumbnail(context);
        stage.content.addView(poster, 0, new FrameLayout.LayoutParams(-1, -1));
        root.addView(stage, new FrameLayout.LayoutParams(-1, -1));

        waiting = new LinearLayout(context);
        waiting.setOrientation(LinearLayout.VERTICAL);
        waiting.setGravity(Gravity.CENTER_HORIZONTAL);
        waiting.setPadding(dp(24), 0, dp(24), 0);
        spinner = new ProgressBar(context);
        spinner.setContentDescription("Opening attachment");
        waiting.addView(spinner);
        message = text(context, 16);
        message.setGravity(Gravity.CENTER);
        message.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        // It can lie over a bright preview.
        message.setBackgroundColor(BAR);
        message.setPadding(dp(12), dp(8), dp(12), dp(8));
        waiting.addView(message, new LinearLayout.LayoutParams(-2, -2));
        retry = button(context, "Retry", 16, () -> {
            requested = true;
            showCurrent(ViewerMath.STAY, kept);
        });
        retry.setBackgroundColor(BAR);
        waiting.addView(retry, new LinearLayout.LayoutParams(dp(120), dp(48)));
        stop = button(context, "Cancel", 16, this::stopLoading);
        stop.setBackgroundColor(BAR);
        stop.setVisibility(View.GONE);
        waiting.addView(stop, new LinearLayout.LayoutParams(dp(120), dp(48)));
        root.addView(waiting, new FrameLayout.LayoutParams(-1, -2, Gravity.CENTER));

        top = new LinearLayout(context);
        top.setGravity(Gravity.CENTER_VERTICAL);
        top.setBackgroundColor(BAR);
        top.setClickable(true);
        TextView back = button(context, "✕", 20, this::close);
        back.setContentDescription("Close");
        top.addView(back, new LinearLayout.LayoutParams(dp(56), dp(56)));
        LinearLayout heading = new LinearLayout(context);
        heading.setOrientation(LinearLayout.VERTICAL);
        who = text(context, 16);
        who.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        who.setSingleLine(true);
        who.setTextAlignment(View.TEXT_ALIGNMENT_VIEW_START);
        who.setEllipsize(TextUtils.TruncateAt.END);
        when = text(context, 13);
        when.setSingleLine(true);
        heading.addView(who);
        heading.addView(when);
        top.addView(heading, new LinearLayout.LayoutParams(0, -2, 1));
        TextView more = button(context, "⋮", 22, () -> {});
        more.setContentDescription("More options");
        more.setOnClickListener(v -> overflow(more));
        top.addView(more, new LinearLayout.LayoutParams(dp(56), dp(56)));
        root.addView(top, new FrameLayout.LayoutParams(-1, -2, Gravity.TOP));

        bottom = new LinearLayout(context);
        bottom.setOrientation(LinearLayout.VERTICAL);
        bottom.setBackgroundColor(BAR);
        bottom.setClickable(true);
        controls = new LinearLayout(context);
        controls.setOrientation(LinearLayout.VERTICAL);
        bottom.addView(controls);
        choices = new LinearLayout(context);
        reactions = new HorizontalScrollView(context);
        reactions.setFillViewport(true);
        reactions.addView(choices);
        reactions.setVisibility(View.GONE);
        bottom.addView(reactions);
        LinearLayout answering = new LinearLayout(context);
        reply = button(context, "Reply", 15, this::replyTo);
        react = button(context, "React", 15, this::toggleReactions);
        for (TextView answer : new TextView[] {reply, react})
            answering.addView(answer, new LinearLayout.LayoutParams(0, -2, 1));
        bottom.addView(answering);
        LinearLayout actions = new LinearLayout(context);
        share = button(context, "Share", 15, () -> {
            Shown shown = load.held();
            MediaAlbum.Item item = album.current();
            whole(shown, () -> {
                leaving = true;
                host.share(item.row, shown.part, shown.data, copy(shown));
            });
        });
        gallery = button(context, "Save to gallery", 15, () -> {
            Shown shown = load.held();
            whole(shown, () -> host.gallery(shown.data, copy(shown)));
        });
        forward = button(context, "Forward", 15, () -> {
            Shown shown = load.held();
            MediaAlbum.Item item = album.current();
            whole(shown, () -> host.forward(item.row, shown.part, shown.data, shown.loop));
        });
        for (TextView action : new TextView[] {share, gallery, forward})
            actions.addView(action, new LinearLayout.LayoutParams(0, -2, 1));
        bottom.addView(actions);
        root.addView(bottom, new FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM));

        // Drawn behind the system bars, so the bars here keep clear of them.
        root.setOnApplyWindowInsetsListener((view, insets) -> {
            int left = insets.getSystemWindowInsetLeft(), right = insets.getSystemWindowInsetRight();
            top.setPadding(left, insets.getSystemWindowInsetTop(), right, 0);
            bottom.setPadding(left, 0, right, insets.getSystemWindowInsetBottom());
            return insets;
        });

        dialog.setContentView(root);
        dialog.setOnDismissListener(d -> finished());
        Window window = dialog.getWindow();
        if (window != null) {
            LockGate.guard(window);
            window.setBackgroundDrawable(new ColorDrawable(Color.TRANSPARENT));
            window.clearFlags(WindowManager.LayoutParams.FLAG_DIM_BEHIND);
            window.addFlags(WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS);
            window.setStatusBarColor(Color.TRANSPARENT);
            window.setNavigationBarColor(Color.TRANSPARENT);
            if (Build.VERSION.SDK_INT >= 28) {
                WindowManager.LayoutParams attributes = window.getAttributes();
                attributes.layoutInDisplayCutoutMode =
                        WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
                window.setAttributes(attributes);
            }
            systemBars(window);
        }
        dialog.show();
        if (window != null) window.setLayout(-1, -1);
        changes = NativeInbox.Changes.observe(path, account, changed);
        readChat();
        ViewerKept previous = kept;
        if (previous == null) {
            showCurrent(ViewerMath.STAY);
            return;
        }
        leaving = previous.leaving;
        requested = previous.asked;
        if (!previous.bars) toggleBars();
        showCurrent(ViewerMath.STAY, previous);
        // What was unsent, or arrived, while the screen was being made.
        verify();
    }

    /** Opens where the viewer of the screen before a turn was. */
    void show(ViewerKept previous) {
        kept = previous;
        previous.album.resume();
        show();
    }

    /**
     * The phone turned: hands over where this one is, with its file, and closes. Null when already closed.
     */
    ViewerKept keep() {
        if (done || album.current() == null) return null;
        ViewerKept next = new ViewerKept(thread, album);
        Shown shown = load.held();
        if (kept != null && kept.item == next.item && (shown == null || shown.data == null)) {
            // Turned again before the file was taken up: it goes on as it came.
            next = kept;
            kept = null;
        } else if (shown != null && shown.data != null) {
            next.carry(shown.part, shown.session, shown.data, shown.loop);
            if (player != null) {
                next.position = player.position();
                next.playing = player.playing();
            }
            next.paused = paused != null && paused.getAsBoolean();
            // The next viewer wipes it now.
            shown.data = null;
        } else if (shown != null && shown.pieces != null && player != null) {
            // What came of it is kept on this phone, or comes again.
            next.position = player.position();
            next.playing = player.playing();
        }
        next.bars = bars;
        next.leaving = leaving;
        next.asked = requested;
        close();
        return next;
    }

    /** Releases everything now; the dismiss notice Android posts afterwards finds nothing left to do. */
    void close() {
        finished();
        if (dialog != null) dialog.dismiss();
    }

    /**
     * The screen is going away: as the old dialog did, the viewer closes with it, unless it opened the other
     * screen, or the screen is only being made again, when {@link #keep} follows.
     */
    void pause() {
        if (leaving) {
            if (player != null) player.pause();
        } else if (!activity.isChangingConfigurations()) close();
    }

    private void finished() {
        if (done) return;
        done = true;
        if (transfer != null) transfer.cancel();
        main.removeCallbacks(progress);
        load.close();
        if (sharpener != null) sharpener.close();
        if (kept != null) kept.release();
        kept = null;
        if (changes != null) changes.remove(changed);
        main.removeCallbacks(check);
        if (stage != null) {
            stage.stop();
            clear(poster);
            clear(olderThumbnail);
            clear(newerThumbnail);
        }
        loads.shutdownNow();
        reads.shutdownNow();
        bulk.shutdownNow();
        closed.run();
    }

    private void systemBars(Window window) {
        int flags = View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION;
        if (!bars) flags |= View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY;
        window.getDecorView().setSystemUiVisibility(flags);
    }

    private void toggleBars() {
        if (done) return;
        bars = !bars;
        closeReactions();
        if (bars) offer();
        int shown = bars ? View.VISIBLE : View.INVISIBLE;
        top.setVisibility(shown);
        bottom.setVisibility(shown);
        Window window = dialog.getWindow();
        if (window != null) systemBars(window);
    }

    /** The picture rests: a zoomed one may need sharper pixels. */
    private void rested() {
        if (done) return;
        if (sharpener == null) {
            if (!stage.picture.zoom.zoomed()) return;
            sharpener = new ViewerSharpener(activity, stage.picture);
        }
        Shown shown = load.held();
        // A large picture stays at the size it was decoded to.
        sharpener.settled(shown == null || shown.data == null ? null : shown.data.bytes());
    }

    // ---- the entry on screen ---------------------------------------------------------------------

    /** Lets go of the previous file and starts on the current entry. {@code arrived} is the step taken to it. */
    private void showCurrent(int arrived) { showCurrent(arrived, null); }

    private void showCurrent(int arrived, ViewerKept from) {
        if (done) return;
        // Any other entry makes what a turn left behind stale.
        if (kept != from) {
            if (kept != null) kept.release();
            kept = null;
        }
        MediaAlbum.Item item = album.current();
        if (item == null) {
            close();
            return;
        }
        album.failed = false;
        stage.stop();
        clear(olderThumbnail);
        clear(newerThumbnail);
        clear(poster);
        heading(item);
        status(null);
        actions(null);
        int edge = ViewerMath.decodeEdge(activity.getResources().getDisplayMetrics().widthPixels,
                activity.getResources().getDisplayMetrics().heightPixels);
        fetched();
        if (transfer != null) transfer.cancel();
        MediaTransfer mine = transfer = new MediaTransfer(!requested && DataSaver.metered(activity));
        // Releases the held file before the next one is fetched.
        load.show(wanted -> fetch(item, edge, from, mine, wanted), shown -> ready(shown, mine, arrived));
        main.removeCallbacks(progress);
        main.postDelayed(progress, CHECK_MS);
        thumbnail(poster, item);
        readMore();
    }

    /** Worker only. Null means unavailable. */
    private Shown fetch(MediaAlbum.Item item, int edge, ViewerKept from, MediaTransfer transfer,
            BooleanSupplier wanted) {
        Shown shown = new Shown();
        long session = shown.session = host.handle();
        if (from != null && from.item == item) {
            shown.position = from.position;
            shown.playing = from.playing;
            shown.paused = from.paused;
        }
        if (session == 0) return shown;
        MediaData carried = from == null ? null : from.take(item, session);
        if (carried != null) {
            shown.data = carried;
            shown.part = from.part();
            return prepare(shown, item, edge, from.loop());
        }
        NativeWebSession.Part part = item.session == session ? item.part : null;
        if (part == null) {
            shown.parts = MediaAlbum.media(host.parts(session, item.row));
            if (shown.parts.isEmpty() || item.ordinal >= shown.parts.size()) return null;
            if (item.part == null && shown.parts.size() > 1) return shown;
            part = shown.parts.get(item.ordinal);
            // A replaced attachment fails instead of opening a different one.
            if (item.part != null && (part.kind != item.part.kind
                    || !TextUtils.equals(part.filename, item.part.filename))) return null;
        }
        shown.part = part;
        if (!wanted.getAsBoolean() || host.handle() != session) return null;
        if (part.kind == NativeInbox.KIND_VIDEO && transfer.whole()) {
            shown.pieces = host.stream(session, item.row, part.token);
            if (!wanted.getAsBoolean() || transfer.cancelled()) {
                shown.release();
                return null;
            }
            if (shown.pieces != null) return prepare(shown, item, edge, null);
        }
        shown.data = host.open(session, item.row, part.token, transfer);
        if (shown.data == null) return null;
        return prepare(shown, item, edge, null);
    }

    /** Makes what goes on screen from the file. {@code loop} is null when it has to be asked. Worker only. */
    private Shown prepare(Shown shown, MediaAlbum.Item item, int edge, Boolean loop) {
        NativeWebSession.Part part = shown.part;
        boolean whole = false;
        try {
            shown.loop = loop != null ? loop
                    : part.kind == NativeInbox.KIND_VIDEO && part.token == 0 && host.loop(shown.session, item.row);
            if (part.kind == NativeInbox.KIND_IMAGE) shown.image = host.picture(shown.data, edge);
            whole = true;
        } finally {
            if (!whole) shown.release();
        }
        return shown;
    }

    private void ready(Shown shown, MediaTransfer mine, int arrived) {
        if (done) return;
        main.removeCallbacks(progress);
        MediaAlbum.Item item = album.current();
        if (shown == null || item == null) {
            failed(mine.failure());
            return;
        }
        if (shown.session == 0) {
            status(OFFLINE);
            return;
        }
        if (shown.session != host.handle()) {
            load.release();
            status(UNAVAILABLE);
            return;
        }
        if (shown.parts != null) album.resolved(shown.parts, shown.session, arrived);
        if (shown.data == null && shown.pieces == null) {
            // Several in one message: they are entries of their own now.
            showCurrent(ViewerMath.STAY);
            return;
        }
        attach(shown);
    }

    private void failed(int why) {
        if (why == MediaTransfer.HELD) {
            status("This large file isn’t loaded by itself on a metered network");
            retry.setText("Load");
        } else {
            status(MediaProgress.refusal(why));
        }
    }

    /** Says how far a large download is, and offers to stop it. */
    private void progress() {
        if (done || transfer == null || waiting.getVisibility() != View.VISIBLE
                || spinner.getVisibility() != View.VISIBLE) return;
        String line = MediaProgress.line(transfer.progress());
        if (line != null) {
            message.setVisibility(View.VISIBLE);
            message.setText(line);
            stop.setVisibility(View.VISIBLE);
        }
        main.postDelayed(progress, CHECK_MS);
    }

    private void stopLoading() {
        if (done || transfer == null) return;
        if (whole != null) {
            fetched();
            return;
        }
        transfer.cancel();
        main.removeCallbacks(progress);
        load.release();
        failed(MediaTransfer.CANCELLED);
    }

    private void attach(Shown shown) {
        spinner.setVisibility(View.GONE);
        waiting.setVisibility(View.GONE);
        // Taken up: nothing of what the screen before left is needed now.
        if (kept != null) kept.release();
        kept = null;
        Context context = dialog.getContext();
        if (shown.part.kind == NativeInbox.KIND_VIDEO) {
            stage.zoomable(false);
            boolean comes = shown.pieces != null;
            ChatPlayer made = comes ? new ChatPlayer(context, shown.pieces, shown.loop)
                    : new ChatPlayer(context, shown.data, true, shown.loop);
            player = made;
            if (comes) {
                Runnable turns = () -> { if (player == made && whole == null) status(null); };
                turns.run();
                made.onWait(waits -> {
                    if (waits) turns.run();
                    else if (player == made && whole == null) waiting.setVisibility(View.GONE);
                });
                made.onFail(() -> main.post(() -> {
                    if (done || player != made) return;
                    load.release();
                    failed(MediaTransfer.FAILED);
                    actions(null);
                }));
            }
            if (shown.position >= 0) made.resume(shown.position, shown.playing);
            stage.content.addView(made, new FrameLayout.LayoutParams(-1, -1));
            controls.addView(made.controls());
            // The surface cuts through what is under it, so the still stays above it until there is a frame.
            poster.bringToFront();
            made.onFirstFrame(() -> {
                if (player != made) return;
                clear(poster);
                if (comes && whole == null) waiting.setVisibility(View.GONE);
            });
            shown.detach = () -> {
                made.release();
                stage.content.removeView(made);
                controls.removeAllViews();
                player = null;
            };
        } else if (shown.image != null) {
            clear(poster);
            stage.picture.set(shown.image);
            stage.zoomable(true);
            Animatable animation = shown.image instanceof Animatable ? (Animatable) shown.image : null;
            if (animation != null) {
                TextView toggle = button(context, "Pause", 15, () -> {});
                toggle.setOnClickListener(v -> {
                    if (animation.isRunning()) { animation.stop(); toggle.setText("Play"); }
                    else { animation.start(); toggle.setText("Pause"); }
                });
                controls.addView(toggle);
                animation.start();
                if (shown.paused) {
                    animation.stop();
                    toggle.setText("Play");
                }
                paused = () -> !animation.isRunning();
            }
            shown.detach = () -> {
                if (sharpener != null) sharpener.release();
                paused = null;
                if (animation != null) animation.stop();
                stage.picture.set(null);
                stage.zoomable(false);
                controls.removeAllViews();
            };
        } else {
            status("This picture can’t be shown. It can still be saved.");
            retry.setVisibility(View.GONE);
        }
        actions(shown);
    }

    /** Null shows the spinner; otherwise the failure, with a way to try again. */
    private void status(String failure) {
        waiting.setVisibility(View.VISIBLE);
        spinner.setVisibility(failure == null ? View.VISIBLE : View.GONE);
        message.setVisibility(failure == null ? View.GONE : View.VISIBLE);
        message.setText(failure == null ? "" : failure);
        retry.setText("Retry");
        retry.setVisibility(failure == null ? View.GONE : View.VISIBLE);
        stop.setVisibility(View.GONE);
    }

    /** Stops fetching the whole of what plays, if that is under way. */
    private void fetched() {
        if (whole == null) return;
        whole.cancel();
        whole = null;
        main.removeCallbacks(progress);
        waiting.setVisibility(View.GONE);
    }

    /** Runs {@code then} once the whole file is here: a video that plays while it comes is fetched for it first. */
    private void whole(Shown shown, Runnable then) {
        MediaAlbum.Item item = album.current();
        if (shown == null || item == null) return;
        if (shown.data != null) {
            then.run();
            return;
        }
        if (shown.pieces == null || whole != null) return;
        MediaTransfer mine = whole = transfer = new MediaTransfer(false);
        status(null);
        main.postDelayed(progress, CHECK_MS);
        try {
            bulk.execute(() -> {
                MediaData got = null;
                try { got = host.open(shown.session, item.row, shown.part.token, mine); }
                catch (RuntimeException | LinkageError | OutOfMemoryError failed) { /* Said below. */ }
                MediaData data = got;
                main.post(() -> {
                    if (done || whole != mine || load.held() != shown) {
                        if (data != null) data.release();
                        return;
                    }
                    fetched();
                    if (data == null) {
                        Toast.makeText(activity, MediaProgress.refusal(mine.failure()), Toast.LENGTH_SHORT).show();
                        return;
                    }
                    shown.data = data;
                    then.run();
                });
            });
        } catch (RejectedExecutionException closing) { fetched(); }
    }

    private static AttachmentExport copy(Shown shown) {
        return AttachmentExport.suggest(shown.part.kind, AttachmentExport.filename(shown.part, null),
                shown.data != null ? shown.data.head() : shown.pieces.head(MediaData.HEAD), shown.loop);
    }

    private void actions(Shown shown) {
        MediaAlbum.Item item = album.current();
        boolean loaded = shown != null && (shown.data != null || shown.pieces != null) && item != null;
        share.setVisibility(loaded ? View.VISIBLE : View.GONE);
        gallery.setVisibility(loaded && ViewerActions.galleryAllowed(Build.VERSION.SDK_INT, shown.part.kind,
                copy(shown).mime) ? View.VISIBLE : View.GONE);
        forward.setVisibility(loaded && host.canForward(item.row) ? View.VISIBLE : View.GONE);
        closeReactions();
        offer();
    }

    private ViewerAnswer answer() {
        MediaAlbum.Item item = album.current();
        return done || item == null ? null : host.answer(item.row);
    }

    /** Reply and React, only where the chat would take them for this entry now. */
    private void offer() {
        ViewerAnswer answer = answer();
        reply.setVisibility(answer != null && answer.replies() ? View.VISIBLE : View.GONE);
        react.setVisibility(answer != null ? View.VISIBLE : View.GONE);
        if (answer == null) closeReactions();
    }

    private void replyTo() {
        ViewerAnswer answer = answer();
        if (answer == null) {
            refused();
            return;
        }
        close();
        if (!host.reply(answer)) refused();
    }

    private void closeReactions() {
        if (reactions.getVisibility() != View.VISIBLE) return;
        reactions.setVisibility(View.GONE);
        choices.removeAllViews();
    }

    private void toggleReactions() {
        if (reactions.getVisibility() == View.VISIBLE) {
            closeReactions();
            return;
        }
        ViewerAnswer answer = answer();
        if (answer == null) {
            refused();
            offer();
            return;
        }
        Context context = dialog.getContext();
        for (String emoji : MessageActions.reactionChoices(answer.mine())) {
            boolean chosen = MessageActions.sameReaction(emoji, answer.mine());
            TextView choice = button(context, emoji, 24, () -> send(answer, emoji));
            choice.setContentDescription((chosen ? "Remove reaction " : "React ") + emoji);
            if (chosen) choice.setBackgroundColor(0x40ffffff);
            choice.setSelected(chosen);
            choices.addView(choice, new LinearLayout.LayoutParams(0, -2, 1));
        }
        TextView more = button(context, "＋", 24, () -> {
            MediaAlbum.Item opened = album.current();
            closeReactions();
            answer.another(emoji -> {
                // The entry can have changed while the picker was open.
                if (!done && album.current() == opened) send(answer, emoji);
            });
        });
        more.setContentDescription("More reactions");
        choices.addView(more, new LinearLayout.LayoutParams(0, -2, 1));
        reactions.setVisibility(View.VISIBLE);
    }

    private void send(ViewerAnswer answer, String emoji) {
        closeReactions();
        if (!answer.react(emoji)) refused();
        offer();
    }

    private void refused() {
        Toast.makeText(activity, "This message can’t be answered right now", Toast.LENGTH_SHORT).show();
    }

    private void overflow(View anchor) {
        PopupMenu menu = new PopupMenu(anchor.getContext(), anchor);
        Shown shown = load.held();
        boolean loaded = shown != null && (shown.data != null || shown.pieces != null);
        if (loaded) menu.getMenu().add("Copy").setOnMenuItemClickListener(i -> {
            MediaAlbum.Item item = album.current();
            if (load.held() == shown && item != null)
                whole(shown, () -> host.copy(item.row, shown.part, shown.data, copy(shown)));
            return true;
        });
        if (loaded) menu.getMenu().add("Save a copy").setOnMenuItemClickListener(i -> {
            // The entry can have changed while the menu was open.
            MediaAlbum.Item item = album.current();
            if (load.held() != shown || item == null) return true;
            whole(shown, () -> {
                leaving = true;
                host.export(item.row, shown.part, shown.data, copy(shown));
            });
            return true;
        });
        MediaAlbum.Item open = album.current();
        // Only a saved message can be shown in the chat.
        if (open != null && !open.row.unsaved) menu.getMenu().add("Show in chat").setOnMenuItemClickListener(i -> {
            MediaAlbum.Item item = album.current();
            if (done || item == null || item.row.unsaved) return true;
            close();
            host.showInChat(item.row);
            return true;
        });
        menu.show();
    }

    private String name(NativeInbox.Message row) {
        if (account.equals(row.senderId)) return "You";
        if (chat != null) {
            String saved = chat.member(row.senderId).shown();
            if (!saved.isEmpty()) return saved;
            if (!chat.peer.isEmpty() && !chat.shownName().isEmpty()) return chat.shownName();
        }
        return row.sender();
    }

    private void heading(MediaAlbum.Item item) {
        // The server's list of a chat's media does not say who sent each.
        String sender = item.row.unsaved && item.row.senderId.isEmpty() ? "" : name(item.row);
        String date = item.row.timestampMs <= 0 ? "" : DateUtils.formatDateTime(activity, item.row.timestampMs,
                DateUtils.FORMAT_SHOW_DATE | DateUtils.FORMAT_SHOW_TIME | DateUtils.FORMAT_ABBREV_MONTH);
        who.setText(sender);
        when.setText(date);
        int kind = item.part == null ? item.row.kind : item.part.kind;
        stage.setContentDescription((kind == NativeInbox.KIND_VIDEO ? "Video" : "Photo")
                + (sender.isEmpty() ? "" : " from " + sender)
                + (date.isEmpty() ? "" : ", " + date) + ". Activate to show or hide the controls");
    }

    /** The small version only. A later part of a message has none: the preview is the first one's. */
    private void thumbnail(Thumbnail view, MediaAlbum.Item item) {
        if (item.ordinal != 0) return;
        host.tile(view, item.row, host.stamp(item.row));
        // The grid's play mark would sit under the spinner and suggest a tap plays it.
        view.setForeground(null);
    }

    private void neighbour(Thumbnail view, int step) {
        clear(view);
        MediaAlbum.Item item = album.peek(step);
        if (item != null) thumbnail(view, item);
    }

    private void clear(Thumbnail view) {
        if (view == null) return;
        host.drop(view);
        view.setTag(null);
        view.setForeground(null);
        view.setImageDrawable(null);
    }

    // ---- the saved gallery -----------------------------------------------------------------------

    private void readChat() {
        try {
            reads.execute(() -> {
                ChatManageFlow.Chat read = null;
                try { read = ChatManageFlow.Chat.parse(NativeChatManager.infoNative(path, account, thread)); }
                catch (RuntimeException | LinkageError unreadable) { /* The names on the rows remain. */ }
                ChatManageFlow.Chat found = read;
                main.post(() -> {
                    if (done || found == null) return;
                    chat = found;
                    MediaAlbum.Item item = album.current();
                    if (item != null) heading(item);
                });
            });
        } catch (RejectedExecutionException closing) { /* Nothing to name. */ }
    }

    private void readMore() {
        if (done || !album.wantsPage()) return;
        album.loading = true;
        String cursor = album.cursor();
        long revision = changes.revision();
        try {
            reads.execute(() -> {
                NativeGallery.Page read = null;
                try { read = NativeGallery.pageNative(path, account, thread, SharedMedia.MEDIA, cursor, MediaAlbum.PAGE); }
                catch (RuntimeException | LinkageError | OutOfMemoryError failed) { /* Neighbours wait. */ }
                NativeGallery.Page page = read;
                main.post(() -> {
                    if (done) return;
                    if (page == null) {
                        album.loading = false;
                        album.failed = true;
                        return;
                    }
                    album.loaded(page.rows, page.next);
                    // A change during the read may have withdrawn one of the rows it returned.
                    if (changes.revision() != revision) later();
                    readMore();
                });
            });
        } catch (RejectedExecutionException closing) { album.loading = false; }
    }

    private void later() {
        if (done) return;
        main.removeCallbacks(check);
        main.postDelayed(check, CHECK_MS);
    }

    /** Re-reads what is listed, so an unsent or removed message is skipped, or closes the viewer. */
    private void verify() {
        if (done) return;
        offer();
        List<MediaAlbum.Check> checks = album.checks();
        verifyElsewhere();
        // First, so that an entry that is gone can step on to one that just arrived.
        readNewer();
        for (MediaAlbum.Check asked : checks) {
            try {
                reads.execute(() -> {
                    NativeGallery.Page read = null;
                    try { read = NativeGallery.currentNative(path, account, thread, asked.tab, asked.ids); }
                    catch (RuntimeException | LinkageError | OutOfMemoryError failed) { /* Asked again. */ }
                    NativeGallery.Page page = read;
                    main.post(() -> {
                        if (done) return;
                        if (page == null) {
                            main.removeCallbacks(check);
                            main.postDelayed(check, RETRY_MS);
                            return;
                        }
                        Set<String> present = new HashSet<>();
                        for (NativeInbox.Message row : page.rows) present.add(row.id);
                        apply(asked, present);
                    });
                });
            } catch (RejectedExecutionException closing) { return; }
        }
    }

    /** As {@link #verify}, for the messages that are not saved: the session says whether they are still there. */
    private void verifyElsewhere() {
        List<NativeInbox.Message> rows = album.elsewhere();
        long session = host.handle();
        if (rows == null || session == 0 || !host.listing()) return;
        try {
            reads.execute(() -> {
                String[] ids = new String[rows.size()];
                Set<String> present = new HashSet<>();
                try {
                    for (int i = 0; i < ids.length; i++) {
                        ids[i] = rows.get(i).id;
                        if (host.parts(session, rows.get(i)) != null) present.add(ids[i]);
                    }
                } catch (RuntimeException | LinkageError | OutOfMemoryError failed) { return; }
                main.post(() -> {
                    if (!done && session == host.handle() && host.listing())
                        apply(new MediaAlbum.Check(SharedMedia.MEDIA, ids), present);
                });
            });
        } catch (RejectedExecutionException closing) { /* The viewer is going. */ }
    }

    private void apply(MediaAlbum.Check asked, Set<String> present) {
        MediaAlbum.Outcome outcome = album.keep(asked, present);
        // What is on screen was removed: what was made of it goes, copies on their way too.
        Shown held = load.held();
        if ((outcome == MediaAlbum.Outcome.EMPTY || outcome == MediaAlbum.Outcome.MOVED)
                && held != null && held.data != null) held.data.revoke();
        if (outcome == MediaAlbum.Outcome.EMPTY) {
            Toast.makeText(activity, "This attachment was removed", Toast.LENGTH_SHORT).show();
            close();
        } else if (outcome == MediaAlbum.Outcome.MOVED) {
            requested = false;
            showCurrent(ViewerMath.STAY);
        }
    }

    /** Lists what reached the chat since, without moving the entry on screen. */
    private void readNewer() {
        NativeInbox.Message mark = album.newest();
        if (mark == null) return;
        long revision = changes.revision();
        try {
            reads.execute(() -> {
                NativeInbox.Message[] read = null;
                try {
                    read = MediaAlbum.head(cursor -> NativeGallery.pageNative(path, account, thread, SharedMedia.MEDIA,
                            cursor, MediaAlbum.PAGE), mark);
                } catch (RuntimeException | LinkageError | OutOfMemoryError failed) { /* The next change asks. */ }
                NativeInbox.Message[] rows = read;
                main.post(() -> {
                    if (done || rows == null || album.arrived(rows) == 0) return;
                    if (stage.dragging()) {
                        neighbour(olderThumbnail, ViewerMath.OLDER);
                        neighbour(newerThumbnail, ViewerMath.NEWER);
                    }
                    // A change during the read may have withdrawn one of the rows it returned.
                    if (changes.revision() != revision) later();
                });
            });
        } catch (RejectedExecutionException closing) { /* Nothing to add to. */ }
    }
}
