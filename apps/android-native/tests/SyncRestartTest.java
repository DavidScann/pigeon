package org.messengpui.nativeapp;

import java.util.HashMap;
import java.util.Map;

/** The restart decision: a saved record and a standing request, and nothing after sign-out. */
public final class SyncRestartTest {
    private static final class Memory implements SyncRestart.Store {
        final Map<String, String> values = new HashMap<>();
        public String getString(String key, String fallback) { return values.containsKey(key) ? values.get(key) : fallback; }
        public void putString(String key, String value) { values.put(key, value); }
        public void remove(String key) { values.remove(key); }
    }
    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }
    public static void main(String[] args) {
        Memory store = new Memory();
        check(!SyncRestart.shouldStart(store, true), "never started: no restart");
        SyncRestart.want(store, "123");
        check(SyncRestart.shouldStart(store, true), "signed in and wanted: start");
        check(!SyncRestart.shouldStart(store, false), "wanted but no saved record: no start");
        check(!SyncRestart.shouldStart((SyncRestart.Store) null, true), "no store: no start");
        SyncRestart.want(store, "");
        SyncRestart.want(store, null);
        check(store.getString(SyncRestart.KEY, null).equals("123"), "empty account does not overwrite");
        SyncRestart.clear(store);
        check(!SyncRestart.shouldStart(store, true), "after sign-out: no start even with a record");
        check(!SyncRestart.shouldStart("", true) && !SyncRestart.shouldStart((String) null, true), "blank account: no start");
        System.out.println("SyncRestartTest: all scenarios passed");
    }
}
