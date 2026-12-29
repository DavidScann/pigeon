package org.messengpui.nativeapp;

import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.function.LongConsumer;

/**
 * The local selection on each poll, and one vote, added option or new poll at a time from the
 * press to its outcome. No Android types, so a host test can drive it. All calls happen on one thread.
 *
 * <p>The server requests behind these commands are unverified against a live account.
 */
final class PollFlow {
    static final long POLL_MS = 300, TIMEOUT_MS = 60_000;

    static final String SENDING_OFF = ChatManageFlow.SENDING_OFF;
    static final String OFFLINE = ChatManageFlow.OFFLINE;
    static final String REFUSED = "Nothing was sent. This cannot be done right now.";
    static final String BUSY = "Still waiting for the last poll change.";
    static final String SENDING = ChatManageFlow.SENDING;
    static final String VOTED = "Vote counted.";
    static final String CREATED = "Poll created.";
    static final String ADDED = "Option added.";
    static final String NOT_CONFIRMED = "Not confirmed: the option may or may not have been added. "
            + "It will not be sent again; check the poll before trying again.";
    static final String FAILED = "Failed. Nothing changed.";
    static final String UNKNOWN = "Unknown: Messenger has not confirmed this. It may or may not have happened. "
            + "It will not be sent again; check the chat before trying again.";

    static final class Command {
        final String thread;
        /** The poll voted on or added to, or 0 for a new poll. */
        final long poll;
        final long[] selected;
        final String question;
        final String[] options;
        /** The option to add, or null. */
        final String added;

        private Command(String thread, long poll, long[] selected, String question, String[] options,
                String added) {
            this.added = added;
            this.thread = thread;
            this.poll = poll;
            this.selected = selected;
            this.question = question;
            this.options = options;
        }

        static Command vote(String thread, long poll, long[] selected) {
            return new Command(thread, poll, selected, "", new String[0], null);
        }

        /** Only for a question and options that {@link Polls#problem} accepts. */
        static Command create(String thread, String question, List<String> options) {
            return new Command(thread, 0, new long[0], Polls.trim(question),
                    Polls.filled(options).toArray(new String[0]), null);
        }

        /** The vote is not named: the one saved when it leaves is sent with it. */
        static Command add(String thread, long poll, String option) {
            return new Command(thread, poll, new long[0], "", new String[0], Polls.trim(option));
        }

        boolean isVote() { return poll != 0 && added == null; }
        boolean isAdd() { return added != null; }
    }

    interface Port {
        boolean online();
        boolean sendingAllowed();
        /** Queues off the main thread, then delivers a request number, or 0 when nothing was queued. */
        void request(Command command, LongConsumer done);
        String state(long request);
    }

    interface Screen {
        /** Ask before creating; exactly one of the two runs, also when the question cannot be shown. */
        void confirm(Command command, Runnable yes, Runnable no);
        /** A short notice. */
        void status(String text);
        /** A selection, a note or the command in flight changed. */
        void changed();
    }

    private final Port port;
    private final NewMessageFlow.Timer timer;
    private final Screen screen;
    private final Map<Long, Set<Long>> picked = new HashMap<>();
    private final Map<Long, String> notes = new HashMap<>();
    /** The length of each option's bar as it was last shown in a chat. */
    private final Map<Long, Integer> shares = new HashMap<>();
    private Command active;
    private Runnable poll;
    private boolean closed;

    PollFlow(Port port, NewMessageFlow.Timer timer, Screen screen) {
        this.port = port;
        this.timer = timer;
        this.screen = screen;
    }

    /** What is ticked: the account's own choice until the person changes it here. */
    Set<Long> selection(Polls.Poll shown) {
        Set<Long> local = picked.get(shown.id);
        if (local == null) return shown.mine();
        Set<Long> out = new HashSet<>();
        for (Polls.Choice choice : shown.choices) if (local.contains(choice.id)) out.add(choice.id);
        return out;
    }

    /** Ticks or unticks a choice. Nothing is sent. */
    void toggle(Polls.Poll shown, long option) {
        if (closed || sending(shown.id)) return;
        Set<Long> next = selection(shown);
        if (!next.remove(option)) next.add(option);
        if (next.equals(shown.mine())) picked.remove(shown.id);
        else picked.put(shown.id, next);
        notes.remove(shown.id);
        screen.changed();
    }

    /** What the bar of an option showed before, so that it grows from there. A new one is shown as it is. */
    int before(long option, int share) {
        Integer last = shares.put(option, share);
        return last == null ? share : last;
    }

    /** The sheet was closed: marks that were not sent are given up. */
    void left(long id) {
        if (!sending(id)) picked.remove(id);
    }

    boolean sending(long id) { return active != null && active.poll == id; }

    boolean canVote(Polls.Poll shown) {
        return !closed && !sending(shown.id) && Polls.canVote(shown, selection(shown));
    }

    /** The outcome of the last vote on this poll, or null. */
    String note(long id) { return notes.get(id); }

    /** The Vote button. The press is the consent, so nothing more is asked. */
    void vote(String thread, Polls.Poll shown) {
        if (!canVote(shown) || !free()) return;
        Command command = Command.vote(thread, shown.id, Polls.ids(selection(shown)));
        active = command;
        send(command, null);
    }

    /** Whether a new poll or option can be started now; says why when it cannot. */
    boolean offer() { return !closed && free(); }

    /** The Add button of the one-field form, which is the consent. {@code queued} closes the form. */
    void add(String thread, Polls.Poll shown, String option, Runnable queued) {
        if (closed || !free()) return;
        String problem = Polls.optionProblem(shown, option);
        if (problem != null) {
            screen.status(problem);
            return;
        }
        Command command = Command.add(thread, shown.id, option);
        active = command;
        send(command, queued);
    }

    /** {@code queued} runs once the command has been accepted, for the form that should then close. */
    void create(Command command, Runnable queued) {
        if (closed || !free()) return;
        active = command;
        boolean[] answered = { false };
        screen.confirm(command, () -> {
            if (answered[0] || closed) return;
            answered[0] = true;
            send(command, queued);
        }, () -> {
            if (answered[0]) return;
            answered[0] = true;
            active = null;
        });
    }

    private boolean free() {
        if (active != null) {
            screen.status(BUSY);
            return false;
        }
        return ready();
    }

    private boolean ready() {
        String refusal = !port.sendingAllowed() ? SENDING_OFF : !port.online() ? OFFLINE : null;
        if (refusal != null) screen.status(refusal);
        return refusal == null;
    }

    private void send(Command command, Runnable queued) {
        // The switch or the connection may have changed while a question was open.
        if (!ready()) {
            active = null;
            return;
        }
        notes.remove(command.poll);
        screen.changed();
        port.request(command, request -> {
            if (closed) return;
            if (request == 0) {
                finish(command, REFUSED);
                return;
            }
            if (queued != null) queued.run();
            screen.status(SENDING);
            await(command, request, timer.now() + TIMEOUT_MS);
        });
    }

    private void await(Command command, long request, long deadline) {
        poll = () -> {
            if (closed) return;
            String state = port.state(request);
            if (("queued".equals(state) || "sent".equals(state)) && timer.now() < deadline) {
                timer.post(poll, POLL_MS);
                return;
            }
            // "absent" means the session that took the command is gone, so its fate is not known.
            if ("done".equals(state)) {
                // Ticks not yet sent stay when an option was added.
                if (command.isVote()) picked.remove(command.poll);
                finish(command, command.isVote() ? VOTED : command.isAdd() ? ADDED : CREATED);
            } else {
                finish(command, "failed".equals(state) ? FAILED : command.isAdd() ? NOT_CONFIRMED : UNKNOWN);
            }
        };
        timer.post(poll, POLL_MS);
    }

    private void finish(Command command, String text) {
        active = null;
        if (command.poll != 0 && !VOTED.equals(text) && !ADDED.equals(text)) notes.put(command.poll, text);
        screen.status(text);
        screen.changed();
    }

    void close() {
        closed = true;
        if (poll != null) timer.cancel(poll);
        poll = null;
    }
}
