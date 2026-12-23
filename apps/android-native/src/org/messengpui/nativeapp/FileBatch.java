package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.function.Consumer;

/**
 * Several files confirmed with one press, sent into one chat one after another, with no Android types so a host
 * test can drive it. Every call is made on the main thread.
 *
 * <p>Each file is one request, made once. The next is prepared only after the one before has left or failed, so
 * one file is in memory, or one large file on disk, at a time. A file that fails does not stop the others and is
 * never tried again. Only a chat that was left, a session that ended, or the person ends the rest.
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
        /** Why the last {@link #prepare} gave nothing, or null. */
        default String why(int index) { return null; }
    }

    /** How a file ended. */
    private static final byte WAITING = 0, SENT = 1, UNKNOWN = 2, FAILED = 3;

    private final Chat chat;
    private final Files files;
    private final int count, captioned;
    private final String caption;
    private final Runnable ended;
    private final byte[] results;
    /** What to say after the name of a file that did not go, or null. */
    private final String[] reasons;
    /** The file being prepared or sent. */
    private int index;
    private long request;
    /** The next file, prepared and not yet handed over. */
    private NativeSendFlow.File made;
    private boolean preparing, done, halted;
    /** Why it ended before every file had its turn, or null. */
    private String why;

    /** {@code caption} goes with the file at {@code captioned}, which must be of a kind that takes one. */
    FileBatch(Chat chat, Files files, int count, String caption, int captioned, Runnable ended) {
        this.chat = chat;
        this.files = files;
        this.count = count;
        this.caption = caption;
        this.captioned = captioned;
        this.ended = ended;
        results = new byte[count];
        reasons = new String[count];
    }

    boolean done() { return done; }

    /** Which file has its turn, from 0. */
    int index() { return index; }

    /** The number of the request that is on its way, or 0. */
    long request() { return request; }

    /** Looks for news and does what is next. Call it until {@link #done}. */
    void step() {
        if (done) return;
        if (request != 0) {
            NativeSendFlow.Outcome outcome = chat.outcome(request);
            if (outcome == null || !NativeE2eeText.sendIsFinal(outcome.state)) {
                if (!chat.live()) {
                    results[index] = UNKNOWN;
                    request = 0;
                    end(NativeE2eeText.sendState("unconfirmed", null, 0));
                }
                return;
            }
            request = 0;
            settle(outcome);
        }
        if (index == count) { end(null); return; }
        if (!chat.open()) { end("This chat was closed or its connection changed."); return; }
        if (halted) { end("Stopped."); return; }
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
        if (id == 0) {
            failed("Not sent. The connection is not ready, or the message was refused.");
            step();
        } else request = id;
    }

    private void settle(NativeSendFlow.Outcome outcome) {
        if ("confirmed".equals(outcome.state)) results[index++] = SENT;
        else if ("unconfirmed".equals(outcome.state)) results[index++] = UNKNOWN;
        else failed(NativeE2eeText.sendState(outcome.state, outcome.reason, outcome.code));
    }

    private void failed(String reason) {
        reasons[index] = reason;
        results[index++] = FAILED;
    }

    private void prepare() {
        preparing = true;
        int at = index;
        boolean[] answered = {false};
        files.prepare(at, file -> {
            if (answered[0]) return;
            answered[0] = true;
            preparing = false;
            if (done) { wipe(file); return; }
            NativeSendFlow.File next = file == null || at != captioned ? file : file.withCaption(caption);
            if (next == null || halted) {
                wipe(file);
                if (!halted) {
                    String reason = files.why(at);
                    failed(reason == null ? "Could not be opened." : reason);
                }
            } else made = next;
            step();
        });
    }

    /** No more files after the one that is on its way or being read. */
    void halt() {
        if (done || halted) return;
        halted = true;
        wipe(made);
        made = null;
        if (request == 0 && !preparing) step();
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
                request = 0;
                settle(outcome);
            }
        }
        end(index == count ? null : "The screen was closed.");
    }

    private void end(String reason) {
        done = true;
        why = reason;
        // One still on its way is not known to have arrived or not.
        if (request != 0) results[index] = UNKNOWN;
        wipe(made);
        made = null;
        ended.run();
    }

    private static void wipe(NativeSendFlow.File file) {
        if (file == null) return;
        Arrays.fill(file.bytes, (byte) 0);
        Arrays.fill(file.thumbnail, (byte) 0);
        if (file.large != null) file.large.release();
    }

    private int number(byte result) {
        int found = 0;
        for (byte one : results) if (one == result) found++;
        return found;
    }

    /** One line without file names, for when there is no screen to list them on. Null when all were sent. */
    String brief() {
        int sent = number(SENT), unknown = number(UNKNOWN), rest = count - sent - unknown;
        if (sent == count) return null;
        String line = "Sent " + sent + " of " + count + " files.";
        if (unknown > 0) line += " " + unknown + (unknown == 1 ? " is" : " are") + " not confirmed: check your phone.";
        if (rest > 0) line += " " + rest + " not sent.";
        return line;
    }

    /** What happened to each file, by name, in the order they were to go. Null when all were sent. */
    String report(List<String> names) {
        int sent = number(SENT);
        if (sent == count) return null;
        StringBuilder text = new StringBuilder("Sent " + sent + " of " + count + " files.");
        if (why != null) text.append(' ').append(why);
        list(text, "Sent", names, SENT, SENT);
        list(text, "Not confirmed, check your phone", names, UNKNOWN, UNKNOWN);
        list(text, "Not sent", names, FAILED, WAITING);
        return text.toString();
    }

    private void list(StringBuilder text, String heading, List<String> names, byte first, byte second) {
        List<Integer> found = new ArrayList<>();
        for (int i = 0; i < count; i++) if (results[i] == first || results[i] == second) found.add(i);
        if (found.isEmpty()) return;
        text.append("\n\n").append(heading).append(':');
        for (int i : found) {
            text.append('\n').append(names.get(i));
            if (reasons[i] != null) text.append(" \u2014 ").append(reasons[i]);
        }
    }
}
