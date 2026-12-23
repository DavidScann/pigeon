package org.messengpui.nativeapp;

import java.util.Arrays;
import java.util.List;
import java.util.function.Consumer;

/**
 * Several files confirmed with one press, sent into one chat one after another, with no Android types so a host
 * test can drive it. Every call is made on the main thread.
 *
 * <p>Each file is one request, made once. The next is prepared only after the one before was confirmed, so one
 * file is in memory at a time. Anything else than a confirmation ends the batch and the rest do not go.
 */
final class FileBatch {
    /**
     * Files from the picker, the keyboard or the clipboard in one go. Each is a message of its own that cannot be
     * taken back together, so the confirm has to stay short enough to read through. An implementation choice.
     */
    static final int LIMIT = 10;

    /** The chat the press was made in. */
    interface Chat {
        /** Whether it is still open, as it was at the press, and connected. */
        boolean open();
        /** Whether it takes a file now. It does not while something else is on its way. */
        boolean ready();
        /** Hands one file over. 0 means nothing was queued. */
        long send(NativeSendFlow.File file);
        /** The newest known state of a request, or null. */
        NativeSendFlow.Outcome outcome(long request);
        /** Whether the session can still report. */
        boolean live();
    }

    interface Files {
        /** Reads and prepares one file. The answer comes on the main thread: null when it cannot be done. */
        void prepare(int index, Consumer<NativeSendFlow.File> done);
    }

    private final Chat chat;
    private final Files files;
    private final int count, captioned;
    private final String caption;
    private final Runnable ended;
    /** Confirmed files, which are the first of the list. The next one is at this index. */
    private int sent;
    private long request;
    /** The next file, prepared and not yet handed over. */
    private NativeSendFlow.File made;
    private boolean preparing, done, unknown;
    /** Why it ended before all were sent, or null. */
    private String why;

    /** {@code caption} goes with the file at {@code captioned}, which must be of a kind that takes one. */
    FileBatch(Chat chat, Files files, int count, String caption, int captioned, Runnable ended) {
        this.chat = chat;
        this.files = files;
        this.count = count;
        this.caption = caption;
        this.captioned = captioned;
        this.ended = ended;
    }

    boolean done() { return done; }

    /** Looks for news and does what is next. Call it until {@link #done}. */
    void step() {
        if (done) return;
        if (request != 0) {
            NativeSendFlow.Outcome outcome = chat.outcome(request);
            if (outcome == null || !NativeE2eeText.sendIsFinal(outcome.state)) {
                if (!chat.live()) end(NativeE2eeText.sendState("unconfirmed", null, 0), true);
                return;
            }
            request = 0;
            if (!"confirmed".equals(outcome.state)) {
                end(NativeE2eeText.sendState(outcome.state, outcome.reason, outcome.code),
                        "unconfirmed".equals(outcome.state));
                return;
            }
            sent++;
        }
        if (sent == count) { end(null, false); return; }
        if (!chat.open()) { end("This chat was closed or its connection changed.", false); return; }
        if (preparing) return;
        if (made == null) {
            prepare();
            return;
        }
        if (!chat.ready()) return;
        NativeSendFlow.File file = made;
        made = null;
        long id = chat.send(file);
        wipe(file);
        if (id == 0) end("Not sent. The connection is not ready, or the message was refused.", false);
        else request = id;
    }

    private void prepare() {
        preparing = true;
        int index = sent;
        boolean[] answered = {false};
        files.prepare(index, file -> {
            if (answered[0]) return;
            answered[0] = true;
            preparing = false;
            if (done) { wipe(file); return; }
            NativeSendFlow.File next = file == null || index != captioned ? file : file.withCaption(caption);
            if (next == null) {
                wipe(file);
                end("A file could not be opened.", false);
                return;
            }
            made = next;
            step();
        });
    }

    /**
     * Ends now because the screen is going away. A request already handed over stays on its way, and a
     * confirmation that has arrived is counted. Does nothing after the end.
     */
    void stop() {
        if (done) return;
        if (request != 0) {
            NativeSendFlow.Outcome outcome = chat.outcome(request);
            if (outcome != null && NativeE2eeText.sendIsFinal(outcome.state)) {
                unknown = "unconfirmed".equals(outcome.state);
                if ("confirmed".equals(outcome.state)) { sent++; request = 0; }
                else if (!unknown) request = 0;
            }
        }
        end(sent == count ? null : "The screen was closed.", unknown);
    }

    private void end(String reason, boolean unconfirmed) {
        done = true;
        why = reason;
        unknown = unconfirmed;
        wipe(made);
        made = null;
        ended.run();
    }

    private static void wipe(NativeSendFlow.File file) {
        if (file == null) return;
        Arrays.fill(file.bytes, (byte) 0);
        Arrays.fill(file.thumbnail, (byte) 0);
    }

    /** Whether the file at {@code sent} was handed over and it is not known to have been refused. */
    private boolean inDoubt() { return unknown || request != 0; }

    /** One line without file names, for when there is no screen to list them on. Null when all were sent. */
    String brief() {
        if (sent == count) return null;
        int rest = count - sent - (inDoubt() ? 1 : 0);
        String line = "Sent " + sent + " of " + count + " files.";
        if (inDoubt()) line += " 1 is not confirmed: check your phone.";
        if (rest > 0) line += " " + rest + " not sent.";
        return line;
    }

    /** What happened to each file, by name, in the order they were to go. Null when all were sent. */
    String report(List<String> names) {
        if (sent == count) return null;
        StringBuilder text = new StringBuilder("Sent " + sent + " of " + count + " files.");
        if (why != null) text.append(' ').append(why);
        list(text, "Sent", names, 0, sent);
        int next = sent;
        if (inDoubt()) list(text, "Not confirmed, check your phone", names, sent, ++next);
        list(text, "Not sent", names, next, count);
        return text.toString();
    }

    private static void list(StringBuilder text, String heading, List<String> names, int from, int to) {
        if (from >= to) return;
        text.append("\n\n").append(heading).append(':');
        for (int i = from; i < to; i++) text.append('\n').append(names.get(i));
    }
}
