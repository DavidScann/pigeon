package org.messengpui.nativeapp;

import java.util.HashMap;
import java.util.Map;

/** The saved choice to send is per account and off until turned on. */
public final class NativeSendSettingTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static final class Memory implements NativeSendSetting.Store {
        final Map<String, Boolean> values = new HashMap<>();
        @Override public boolean getBoolean(String key, boolean fallback) { return values.containsKey(key) ? values.get(key) : fallback; }
        @Override public void putBoolean(String key, boolean value) { values.put(key, value); }
    }

    public static void main(String[] args) {
        Memory store = new Memory();
        check(!NativeSendSetting.allowed(store, "100000000000001"), "off by default");
        NativeSendSetting.set(store, "100000000000001", true);
        check(NativeSendSetting.allowed(store, "100000000000001"), "on after turning on");
        check(!NativeSendSetting.allowed(store, "100000000000002"), "another account stays off");
        NativeSendSetting.set(store, "100000000000001", false);
        check(!NativeSendSetting.allowed(store, "100000000000001"), "off again");
        for (String bad : new String[] { null, "", "abc", "12 3", "1/2", "../1", "123456789012345678901234567890123" }) {
            NativeSendSetting.set(store, bad, true);
            check(!NativeSendSetting.allowed(store, bad), "never allowed for " + bad);
            check(NativeSendSetting.key(bad) == null, "no key for " + bad);
        }
        check(store.values.size() == 1, "nothing stored for unusable accounts");
        check(!NativeSendSetting.allowed(null, "1"), "no store, no sending");
        check("allow_send.7".equals(NativeSendSetting.key("7")), "key shape");
        System.out.println("NativeSendSettingTest ok (" + checks + " checks)");
    }
}
