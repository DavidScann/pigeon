package org.messengpui.nativeapp;

import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;
import java.util.WeakHashMap;
import java.util.concurrent.Executor;
import java.util.function.Consumer;

/**
 * Ties the voice bubbles of a chat to the one {@link VoicePlayer}: which message each bubble shows, what it
 * states about its sound, and when its file is read. Nothing is downloaded before a press, and a large file is
 * downloaded to disk and played from there. Main thread only,
 * except the reads handed to the worker.
 */
final class VoiceRows {
    /** What is read of a saved message. Called on the worker. */
    interface Files {
        /** The live session, or 0. */
        long session();
        /** The token of the message's one attachment, or null when it has none, several, or is gone. */
        Long token(long session, NativeInbox.Message row);
        /** The file, of any size, which the caller lets go of; null when {@code transfer} says why or not. */
        MediaData load(long session, NativeInbox.Message row, long token, MediaTransfer transfer);
        /** As {@link NativeWebSession#voiceNative}, from the saved message alone. */
        byte[] shape(long session, NativeInbox.Message row);
    }

    /** Lengths and bars are kept for this many messages, about 250 bytes each. */
    private static final int REMEMBERED = 64;

    private final Files files;
    private final Executor worker;
    private final Consumer<Runnable> ui;
    private final Runnable offline;
    final VoicePlayer player;
    private final Map<String, VoicePlayer.Shape> shapes = new LinkedHashMap<String, VoicePlayer.Shape>(16, .75f, true) {
        @Override protected boolean removeEldestEntry(Map.Entry<String, VoicePlayer.Shape> eldest) {
            return size() > REMEMBERED;
        }
    };
    private final Set<String> reading = new HashSet<>();
    private final WeakHashMap<VoiceBubble, String> bubbles = new WeakHashMap<>();
    /** The message the player was last given, and its key for the worker to check before it downloads. */
    private NativeInbox.Message playing;
    private volatile String wanted;
    private boolean closed;

    /** {@code offline} tells the person that nothing can be fetched now. */
    VoiceRows(Files files, VoicePlayer.Host output, Executor worker, Consumer<Runnable> ui, Runnable offline) {
        this.files = files;
        this.worker = worker;
        this.ui = ui;
        this.offline = offline;
        player = new VoicePlayer(new VoicePlayer.Host() {
            @Override public VoicePlayer.Engine engine() { return output.engine(); }
            @Override public boolean takeSound(Runnable lost) { return output.takeSound(lost); }
            @Override public void giveSound() { output.giveSound(); }
            @Override public void later(Runnable task, long delay) { output.later(task, delay); }
            @Override public void cancel(Runnable task) { output.cancel(task); }
            @Override public void learned(String key, int millis) {
                VoicePlayer.Shape known = shapes.get(key);
                shapes.put(key, new VoicePlayer.Shape(millis, known == null ? null : known.bars));
            }
        });
    }

    /** {@code view} shows this message now, or none when {@code row} is null. */
    void bind(VoiceBubble view, NativeInbox.Message row, String said, String told) {
        if (row == null) {
            bubbles.remove(view);
            player.forget(view);
            return;
        }
        String key = row.threadId + "\n" + row.id;
        bubbles.put(view, key);
        VoicePlayer.Shape shape = shapes.get(key);
        view.message(row.kind == NativeInbox.KIND_AUDIO ? "audio" : "voice message",
                shape == null ? null : shape.bars, said, told, new VoiceBubble.Control() {
                    @Override public void press() { VoiceRows.this.press(view, key, row); }
                    @Override public void seek(float part) { player.seek(key, part); }
                    @Override public void faster() { player.faster(); }
                });
        player.show(view, key, shape == null ? 0 : shape.millis);
        if (shape == null) read(key, row);
    }

    private void press(VoiceBubble view, String key, NativeInbox.Message row) {
        if (closed) return;
        long session = files.session();
        // What is loaded plays without a connection; anything else needs one.
        if (session == 0 && (!key.equals(player.key()) || player.phase() == VoicePlayer.FAILED)) {
            offline.run();
            return;
        }
        playing = row;
        wanted = key;
        VoicePlayer.Shape shape = shapes.get(key);
        // Tapped, so of any size on any network.
        MediaTransfer transfer = new MediaTransfer(false);
        player.press(view, key, shape == null ? 0 : shape.millis, new VoicePlayer.Fetch() {
            @Override public void fetch(Consumer<MediaData> done) {
                worker.execute(() -> {
                    MediaData file = null;
                    try {
                        if (key.equals(wanted) && session == files.session()) {
                            Long token = files.token(session, row);
                            if (token != null) file = files.load(session, row, token, transfer);
                        }
                    } catch (RuntimeException | LinkageError | OutOfMemoryError unavailable) { file = null; }
                    MediaData read = file;
                    ui.accept(() -> {
                        boolean stale = closed || session != files.session();
                        if (stale && read != null) read.release();
                        done.accept(stale ? null : read);
                    });
                });
            }
            @Override public void cancel() { transfer.cancel(); }
        });
    }

    /** The stated length and bars, from the saved message alone. */
    private void read(String key, NativeInbox.Message row) {
        long session = files.session();
        if (session == 0 || closed || !reading.add(key)) return;
        worker.execute(() -> {
            byte[] stated = null;
            try { stated = files.shape(session, row); }
            catch (RuntimeException | LinkageError unavailable) { /* A plain line. */ }
            VoicePlayer.Shape shape = VoicePlayer.Shape.of(stated);
            ui.accept(() -> {
                reading.remove(key);
                if (closed || session != files.session() || shapes.containsKey(key)) return;
                shapes.put(key, shape);
                for (Map.Entry<VoiceBubble, String> entry : bubbles.entrySet()) {
                    if (!key.equals(entry.getValue())) continue;
                    entry.getKey().shape(shape.bars);
                    player.show(entry.getKey(), key, shape.millis);
                }
            });
        });
    }

    /** Something else is about to make a sound, or the screen is away. */
    void pause() { player.pause(); }

    /** The chat was left: the player and its file go. */
    void stop() {
        wanted = null;
        playing = null;
        player.stop();
    }

    /** The chat's messages changed: one that was unsent or removed does not go on playing. */
    void changed() {
        NativeInbox.Message row = playing;
        long session = files.session();
        if (closed || row == null || session == 0) return;
        player.check(answer -> worker.execute(() -> {
            boolean gone = false;
            try { gone = files.token(session, row) == null; }
            catch (RuntimeException | LinkageError unavailable) { /* Looked at again next time. */ }
            boolean result = gone;
            ui.accept(() -> answer.accept(result && session == files.session()));
        }));
    }

    /** A message disappeared, so nothing read about any stays. */
    void forgetRemoved() {
        shapes.clear();
        changed();
    }

    void close() {
        closed = true;
        stop();
        bubbles.clear();
        shapes.clear();
    }
}
