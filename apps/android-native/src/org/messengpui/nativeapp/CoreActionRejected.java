package org.messengpui.nativeapp;

/** An action failed validation against a readable, unchanged Rust snapshot. */
public final class CoreActionRejected extends Exception {
    public final String code;
    public CoreActionRejected(String code, String message) {
        super(message);
        if (!isActionCode(code)) throw new IllegalArgumentException("Not an action rejection code");
        this.code = code;
    }
    public static boolean isActionCode(String code) {
        return "input_invalid".equals(code) || "action_invalid".equals(code)
            || "action_too_large".equals(code) || "core_error".equals(code)
            || "snapshot_too_large".equals(code);
    }
}
