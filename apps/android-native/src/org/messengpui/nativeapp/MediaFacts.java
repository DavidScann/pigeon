package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Executor;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.Consumer;

/**
 * What a saved message states about its attachment besides the picture: how long a video runs, and what a file is
 * called and how large it is. Nothing is fetched from the network. Main thread only, except the reads handed to
 * the worker.
 */
final class MediaFacts {
    /** What is read of a saved message. Called on the worker. */
    interface Files {
        /** The live session, or 0. */
        long session();
        /** The file's name, or null when it is not known. */
        String name(long session, NativeInbox.Message row);
        /** The stated size, or 0. */
        long size(long session, NativeInbox.Message row);
        /** The stated length of a video in seconds, or 0. */
        int seconds(long session, NativeInbox.Message row);
    }

    static final class Fact {
        final String name;
        final long size;
        final int seconds;

        Fact(String name, long size, int seconds) {
            this.name = name == null ? "" : name.trim();
            this.size = Math.max(0, size);
            this.seconds = Math.max(0, seconds);
        }

        private boolean says() { return !name.isEmpty() || size > 0 || seconds > 0; }
    }

    private static final int REMEMBERED = 256;

    private final Files files;
    private final Executor worker;
    private final Consumer<Runnable> ui;
    private final Map<String, Fact> known = new LinkedHashMap<String, Fact>(16, .75f, true) {
        @Override protected boolean removeEldestEntry(Map.Entry<String, Fact> eldest) { return size() > REMEMBERED; }
    };
    /** Who waits for a read that is under way. */
    private final Map<String, List<Consumer<Fact>>> waiting = new HashMap<>();
    private boolean closed;

    MediaFacts(Files files, Executor worker, Consumer<Runnable> ui) {
        this.files = files;
        this.worker = worker;
        this.ui = ui;
    }

    /** What is known now, or null; then {@code later} is told once when something was read. */
    Fact of(NativeInbox.Message row, Consumer<Fact> later) {
        String key = row.threadId + "\n" + row.id;
        Fact fact = known.get(key);
        if (fact != null) return fact;
        long session = files.session();
        if (closed || session == 0 || row.unsent) return null;
        List<Consumer<Fact>> others = waiting.get(key);
        if (others != null) {
            others.add(later);
            return null;
        }
        List<Consumer<Fact>> asked = new ArrayList<>();
        asked.add(later);
        waiting.put(key, asked);
        try {
            worker.execute(() -> {
                Fact read = null;
                try {
                    boolean video = row.kind == NativeInbox.KIND_VIDEO;
                    read = video ? new Fact(null, 0, files.seconds(session, row))
                            : new Fact(files.name(session, row), files.size(session, row), 0);
                } catch (RuntimeException | LinkageError unavailable) { /* The plain look stays. */ }
                Fact result = read;
                ui.accept(() -> {
                    List<Consumer<Fact>> askers = waiting.remove(key);
                    if (closed || result == null || session != files.session()) return;
                    // A file whose name has not arrived yet is asked about again when it is next shown.
                    if (result.says() || row.kind == NativeInbox.KIND_VIDEO) known.put(key, result);
                    if (askers != null && result.says()) for (Consumer<Fact> asker : askers) asker.accept(result);
                });
            });
        } catch (RejectedExecutionException busy) { waiting.remove(key); }
        return null;
    }

    void close() {
        closed = true;
        known.clear();
        waiting.clear();
    }

    /** "0:04", "12:30" or "1:02:03"; "" when the length is not known. */
    static String length(int seconds) {
        if (seconds <= 0) return "";
        int hours = seconds / 3600, minutes = seconds / 60 % 60, rest = seconds % 60;
        String end = (rest < 10 ? "0" : "") + rest;
        return hours == 0 ? minutes + ":" + end : hours + ":" + (minutes < 10 ? "0" : "") + minutes + ":" + end;
    }
}
