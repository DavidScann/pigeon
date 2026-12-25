package org.messengpui.nativeapp;

import java.util.function.Consumer;

/**
 * When the words of the sticker and GIF search are sent: on submit, or once the person stops typing. Nothing else
 * sends them, the same words are not sent twice in a row, and nothing goes after {@link #close}. No Android
 * here: the screen hands in its clock.
 *
 * <p>Implementation choice: the length of the pause and the two letters it needs.
 */
final class SearchPause {
    static final long PAUSE_MS = 400;
    static final int FEWEST = 2;

    interface Clock {
        void later(Runnable task, long delay);
        void cancel(Runnable task);
    }

    private final Clock clock;
    private final Consumer<String> send;
    private final Runnable paused = this::deliver;
    private String typed = "", sent;
    private boolean closed;

    SearchPause(Clock clock, Consumer<String> send) {
        this.clock = clock;
        this.send = send;
    }

    /** The field's text changed. */
    void typed(String text) {
        clock.cancel(paused);
        typed = text.trim();
        if (!closed && typed.length() >= FEWEST) clock.later(paused, PAUSE_MS);
    }

    /** The person pressed the search key: one letter or emoji is enough then. */
    void submitted(String text) {
        clock.cancel(paused);
        typed = text.trim();
        deliver();
    }

    /** The search for {@code words} brought no answer, so the same words may be sent again. */
    void failed(String words) {
        if (words.equals(sent)) sent = null;
    }

    /** The field was emptied: any words may be sent again. */
    void forget() { sent = null; }

    void close() {
        closed = true;
        clock.cancel(paused);
    }

    private void deliver() {
        if (closed || typed.isEmpty() || typed.equals(sent)) return;
        sent = typed;
        send.accept(typed);
    }
}
