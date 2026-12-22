package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collection;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * The Reply actions already acted on. A claim is written durably before anything is sent, so a
 * repeated broadcast or a restarted process can never send a reply twice. It holds random tokens and
 * chat IDs, never text. No Android types.
 */
final class ReplyLedger {
    interface Store {
        Map<String,String> read();
        /** True only once the change is on disk. */
        boolean write(String key, String value, Collection<String> remove);
    }

    enum Claim { NEW, SEEN, NOT_SAVED }

    static final int LIMIT = 128;
    private static final String RUNNING = "R", DONE = "D";

    private final Store store;

    ReplyLedger(Store store) { this.store = store; }

    synchronized Claim claim(String token, String thread) {
        Map<String,String> all = store.read();
        if (all.containsKey(token)) return Claim.SEEN;
        long last = 0;
        for (String value : all.values()) last = Math.max(last, order(value));
        // Forget the oldest ones. Their one-shot actions are long gone.
        List<String> old = new ArrayList<>();
        if (all.size() >= LIMIT) {
            List<Map.Entry<String,String>> entries = new ArrayList<>(all.entrySet());
            entries.sort((a, b) -> Long.compare(order(a.getValue()), order(b.getValue())));
            for (int i = 0; i <= entries.size() - LIMIT; i++) old.add(entries.get(i).getKey());
        }
        return store.write(token, (last + 1) + " " + RUNNING + " " + thread, old) ? Claim.NEW : Claim.NOT_SAVED;
    }

    /** The outcome was shown, so there is nothing left to report about this one. */
    synchronized void done(String token) {
        String value = store.read().get(token);
        if (value == null) return;
        String[] parts = value.split(" ", 3);
        if (parts.length == 3) store.write(token, parts[0] + " " + DONE + " " + parts[2], Collections.<String>emptyList());
    }

    /** Claims that never reported an outcome and are not running here: token to chat. A process
     * that died while sending leaves these, and whether they arrived is unknown. */
    synchronized Map<String,String> unfinished(Set<String> running) {
        Map<String,String> result = new LinkedHashMap<>();
        for (Map.Entry<String,String> entry : store.read().entrySet()) {
            String[] parts = entry.getValue().split(" ", 3);
            if (parts.length == 3 && RUNNING.equals(parts[1]) && !running.contains(entry.getKey()))
                result.put(entry.getKey(), parts[2]);
        }
        return result;
    }

    private static long order(String value) {
        try { return Long.parseLong(value.substring(0, value.indexOf(' '))); }
        catch (RuntimeException malformed) { return 0; }
    }
}
