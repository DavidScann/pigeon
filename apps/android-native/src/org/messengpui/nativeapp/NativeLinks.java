package org.messengpui.nativeapp;

import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import java.io.ByteArrayOutputStream;
import java.util.concurrent.LinkedBlockingDeque;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;

/**
 * Makes the card of a link in a text for an encrypted chat. No server can read such a text, so this phone
 * opens the page, as any visitor would and with nothing of the account.
 */
final class NativeLinks {
    /** The longest side of the picture sent along. */
    private static final int EDGE = 640;
    private static final ThreadPoolExecutor WORKER = new ThreadPoolExecutor(2, 2, 10, TimeUnit.SECONDS,
            new LinkedBlockingDeque<>(4), new ThreadPoolExecutor.DiscardOldestPolicy());

    static { WORKER.allowCoreThreadTimeOut(true); }

    private NativeLinks() {}

    static native String[] pageNative(String url);
    static native byte[] pictureNative(String url);

    /**
     * Hands over the card of {@code link} once it is known, and again when its picture is. Nothing at all for a
     * page without one. {@code wanted} is asked before each request; both run on the worker.
     */
    static void load(String link, boolean pictures, BooleanSupplier wanted, Consumer<LinkDraft.Card> done) {
        load(link, pictures, wanted, done, () -> { });
    }

    /** {@code ended} runs on the worker when nothing more will come, unless the link was crowded out by others. */
    static void load(String link, boolean pictures, BooleanSupplier wanted, Consumer<LinkDraft.Card> done, Runnable ended) {
        try {
            WORKER.execute(() -> {
                try {
                    if (!wanted.getAsBoolean()) return;
                    String[] page = pageNative(LinkDraft.address(link));
                    if (page == null) return;
                    LinkDraft.Card card = new LinkDraft.Card(link, page[0], page[1], page[2], page[3], null, 0, 0);
                    done.accept(card);
                    if (page[4].isEmpty() || !pictures || !wanted.getAsBoolean()) return;
                    byte[] data = pictureNative(page[4]);
                    LinkDraft.Card whole = data == null ? null : pictured(card, data);
                    if (whole != null) done.accept(whole);
                } catch (RuntimeException | LinkageError | OutOfMemoryError unavailable) {
                    // The message goes without it.
                } finally {
                    ended.run();
                }
            });
        } catch (RejectedExecutionException closing) {
            ended.run();
        }
    }

    private static LinkDraft.Card pictured(LinkDraft.Card card, byte[] data) {
        Bitmap found = WebChatTools.sample(data, EDGE);
        if (found == null) return null;
        // A JPEG has nothing see-through.
        Bitmap drawn = Bitmap.createBitmap(found.getWidth(), found.getHeight(), Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(drawn);
        canvas.drawColor(Color.WHITE);
        canvas.drawBitmap(found, 0, 0, null);
        found.recycle();
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        boolean made = drawn.compress(Bitmap.CompressFormat.JPEG, 80, out);
        LinkDraft.Card whole = made ? card.with(out.toByteArray(), drawn.getWidth(), drawn.getHeight()) : null;
        drawn.recycle();
        return whole;
    }
}
