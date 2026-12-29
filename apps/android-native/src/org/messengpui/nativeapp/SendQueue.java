package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;

/**
 * Files on their way into chats, one made ready at a time and in the order they were sent off. Each has its row in
 * the chat from the press on; see {@link NativeSendFlow#make}. No Android types; main thread.
 */
final class SendQueue {
    /** Files handed over whose upload has not ended, at most: what they hold is in memory meanwhile. */
    static final int UNDER_WAY = 3;

    /** Makes one file ready. */
    interface Maker {
        /**
         * {@code done} gets the file, which the queue lets go of, or null and why it cannot be sent. Later, and on
         * the main thread.
         */
        void make(LargeAttachment.Watch watch, java.util.function.BiConsumer<NativeSendFlow.File, String> done);

        /** The source is not needed any more. */
        void close();

        /** What it is made from, to find its row by. */
        Object source();

        /** The pictures it is sent together with, as {@link NativeSendFlow.File#set}, or null. */
        default String set() { return null; }

        /** Whether that set goes as one message, which leaves once all of it is uploaded. */
        default boolean joined() { return false; }
    }

    /** What the queue cannot do itself. */
    interface World {
        /** Bytes uploaded and in all of a large file, or null for any other. */
        long[] uploaded(long request);
        void cancel(long request);
        /** The uploads of a set that goes as one message are sent, or given back. Harmless when repeated. */
        void settle(String set, boolean send);
        void wipe(NativeSendFlow.File file);
        void say(String words);
        boolean signingOut();
    }

    /** One file: what its row shows and the row's ways to stop it. */
    final class Entry implements NativeSendFlow.Trip {
        private final NativeSendFlow flow;
        private final Maker maker;
        /** Whether making it ready takes long enough to be part of what the ring shows. */
        private final boolean slow;
        private NativeSendFlow.Waiting row;
        private LargeAttachment.Watch watch;
        private NativeSendFlow.File ready;
        private long request;
        private boolean closed;
        /** Uploaded, and waits for the rest of its set. */
        private boolean held;

        private Entry(NativeSendFlow flow, Maker maker, boolean slow) {
            this.flow = flow; this.maker = maker; this.slow = slow;
        }

        @Override public float done() {
            if (request != 0) {
                long[] sent = world.uploaded(request);
                if (sent == null || sent[1] <= 0) return slow ? .5f : -1;
                float part = Math.min(1f, (float) sent[0] / sent[1]);
                return slow ? .5f + part / 2 : part;
            }
            LargeAttachment.Watch now = watch;
            return now == null || now.percent < 0 ? -1 : now.percent / 200f;
        }

        @Override public String set() { return maker.set(); }

        @Override public boolean joined() { return maker.joined(); }

        @Override public boolean stoppable() { return request == 0 || world.uploaded(request) != null; }

        @Override public void stop() {
            if (request != 0) { world.cancel(request); return; }
            if (watch != null) watch.cancel();
            flow.stopped(row);
            step();
        }

        @Override public void again(NativeSendFlow.Waiting next) {
            row = next;
            request = 0;
            held = false;
            waiting.add(this);
            step();
        }

        @Override public void over() {
            if (closed) return;
            closed = true;
            waiting.remove(this);
            joined.remove(this);
            if (watch != null) watch.cancel();
            maker.close();
        }
    }

    private final World world;
    private final List<Entry> waiting = new ArrayList<>(), under = new ArrayList<>();
    /** Those of sets that go as one message, for as long as they have a row. */
    private final List<Entry> joined = new ArrayList<>();
    /** The one being made ready, or made and waiting for its turn. */
    private Entry current;

    SendQueue(World world) { this.world = world; }

    /** Puts the file's row into the open chat and has it made ready in its turn. Null when the chat takes nothing now. */
    NativeSendFlow.Waiting add(NativeSendFlow chat, String thread, NativeSendFlow.Thing thing, String caption, String reply,
            Object picture, boolean slow, Maker maker) {
        Entry entry = new Entry(chat.apart(), maker, slow);
        entry.row = chat.make(thread, thing, caption, reply, picture, entry);
        if (entry.row == null) return null;
        waiting.add(entry);
        if (maker.set() != null && maker.joined()) joined.add(entry);
        return entry.row;
    }

    /** A better picture for the row of this source, when it still waits. */
    void show(Object source, Object picture) {
        List<Entry> all = new ArrayList<>(waiting);
        all.addAll(under);
        if (current != null) all.add(current);
        for (Entry one : all) if (picture != null && one.maker.source() == source)
            one.row = one.flow.show(one.row, picture);
    }

    /** Whether {@link #step} still has something to do. */
    boolean busy() { return current != null || !waiting.isEmpty() || !under.isEmpty(); }

    /** Goes on where it can. Call it while {@link #busy}. */
    void step() {
        // News of one can put it back among those that wait, which comes back here.
        for (Entry one : new ArrayList<>(under)) {
            if (one.request != 0) one.flow.refresh();
            if (one.request == 0) { under.remove(one); continue; }
            NativeSendFlow.Outcome outcome = one.flow.outcome(one.request);
            one.held = outcome != null && "held".equals(outcome.state);
            if (!one.flow.live() || outcome != null && NativeE2eeText.sendIsFinal(outcome.state)) under.remove(one);
        }
        if (world.signingOut()) {
            if (current != null && current.watch != null) current.watch.cancel();
            for (Entry one : new ArrayList<>(waiting)) one.flow.stopped(one.row);
            waiting.clear();
        }
        // Those of an account that is not open any more would hold up the ones of the account that is.
        for (Entry one : new ArrayList<>(waiting)) if (one.flow.left()) { waiting.remove(one); one.flow.failed(one.row); }
        if (current != null && current.ready != null) hand();
        while (current == null && !waiting.isEmpty()) {
            Entry next = waiting.remove(0);
            if (next.flow.wants(next.row)) make(next);
        }
        settle();
    }

    /** A set of which nothing is on its way any more goes as one message, or is given back when a part failed. */
    private void settle() {
        java.util.Map<String, Boolean> whole = new java.util.LinkedHashMap<>();
        java.util.Map<String, String> names = new java.util.HashMap<>();
        java.util.Set<String> moving = new java.util.HashSet<>();
        for (Entry one : joined) {
            String set = one.maker.set().split(" ")[0];
            names.putIfAbsent(set, one.maker.set());
            if (one == current || waiting.contains(one) || under.contains(one) && !one.held) moving.add(set);
            whole.merge(set, one.held, Boolean::logicalAnd);
        }
        for (java.util.Map.Entry<String, Boolean> set : whole.entrySet())
            if (!moving.contains(set.getKey())) world.settle(names.get(set.getKey()), set.getValue());
    }

    /** How many uploads have not ended. One that waits for its set holds nothing in memory. */
    private int uploading() {
        int found = 0;
        for (Entry one : under) if (!one.held) found++;
        return found;
    }

    private void make(Entry entry) {
        current = entry;
        LargeAttachment.Watch watch = entry.watch = new LargeAttachment.Watch();
        entry.maker.make(watch, (file, why) -> {
            entry.watch = null;
            if (file == null || watch.cancelled() || !entry.flow.wants(entry.row)) {
                if (file != null) world.wipe(file);
                current = null;
                if (!watch.cancelled() && entry.flow.wants(entry.row)) {
                    entry.flow.failed(entry.row);
                    if (why != null) world.say(why);
                }
            } else entry.ready = file;
            step();
        });
    }

    /** Hands the ready file over once there is room and a connection for it. It waits as long as that takes. */
    private void hand() {
        Entry entry = current;
        boolean left = entry.flow.left(), wanted = entry.flow.wants(entry.row) && !left;
        if (left) entry.flow.failed(entry.row);
        if (wanted && (uploading() >= UNDER_WAY || !entry.flow.takes(entry.row))) return;
        NativeSendFlow.File file = entry.ready;
        entry.ready = null;
        current = null;
        if (wanted) {
            NativeSendFlow.Waiting sent = entry.flow.made(entry.row, file);
            if (sent == null) entry.flow.failed(entry.row);
            else {
                entry.row = sent;
                entry.request = entry.flow.numbered(sent);
                under.add(entry);
            }
        }
        world.wipe(file);
    }
}
