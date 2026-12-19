package org.messengpui.nativeapp;

import java.nio.charset.StandardCharsets;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * Validates a Meta web-session cookie header captured from the sign-in WebView.
 *
 * <p>This proves only that the browser holds session-shaped cookies for one decimal account.
 * The Rust connector must still load the messages page and confirm the same account before
 * any chat is shown. Values never appear in {@link #toString()} or exception messages.
 */
final class WebSessionCookies {
    static final int MAX_HEADER_CHARS = 16 * 1024;
    static final int MAX_COOKIES = 64;
    private static final int MAX_NAME_CHARS = 64;
    private static final String[] REQUIRED = {"c_user", "xs", "datr"};

    enum Failure { EMPTY, TOO_LARGE, MALFORMED, CONFLICT, MISSING_REQUIRED, INVALID_ACCOUNT }

    static final class Invalid extends Exception {
        private static final long serialVersionUID = 1L;
        final Failure failure;
        Invalid(Failure failure) { super("Web session cookies rejected: " + failure.name()); this.failure = failure; }
    }

    private final String accountId;
    private final LinkedHashMap<String, String> cookies;

    private WebSessionCookies(String accountId, LinkedHashMap<String, String> cookies) {
        this.accountId = accountId;
        this.cookies = cookies;
    }

    String accountId() { return accountId; }

    /** True once the WebView holds every cookie a signed-in session needs; never throws. */
    static boolean looksSignedIn(String header) {
        try { parse(header); return true; } catch (Invalid ignored) { return false; }
    }

    /** Parses {@code CookieManager.getCookie()} output: {@code name=value; name2=value2}. */
    static WebSessionCookies parse(String header) throws Invalid {
        if (header == null || header.trim().isEmpty()) throw new Invalid(Failure.EMPTY);
        if (header.length() > MAX_HEADER_CHARS) throw new Invalid(Failure.TOO_LARGE);
        LinkedHashMap<String, String> result = new LinkedHashMap<>();
        for (String part : header.split(";", -1)) {
            String pair = part.trim();
            if (pair.isEmpty()) continue;
            int equals = pair.indexOf('=');
            if (equals <= 0) throw new Invalid(Failure.MALFORMED);
            String name = pair.substring(0, equals).trim();
            String value = pair.substring(equals + 1).trim();
            if (!validName(name) || !validValue(value)) throw new Invalid(Failure.MALFORMED);
            String previous = result.get(name);
            if (previous != null) {
                // CookieManager can list one name for both host and domain scope. Identical
                // copies collapse. Conflicting session cookies cannot be resolved safely.
                if (!previous.equals(value) && isRequired(name)) throw new Invalid(Failure.CONFLICT);
                continue;
            }
            if (result.size() >= MAX_COOKIES) throw new Invalid(Failure.TOO_LARGE);
            result.put(name, value);
        }
        for (String name : REQUIRED) {
            String value = result.get(name);
            if (value == null || value.isEmpty()) throw new Invalid(Failure.MISSING_REQUIRED);
        }
        String account = result.get("c_user");
        if (!decimalAccount(account)) throw new Invalid(Failure.INVALID_ACCOUNT);
        return new WebSessionCookies(account, result);
    }

    /**
     * Versioned plaintext for {@link NativeSessionStore}: a JSON object holding the account
     * and a canonical cookie header. The caller owns and must clear the returned buffer.
     */
    byte[] toStoredBytes() {
        StringBuilder header = new StringBuilder();
        for (Map.Entry<String, String> entry : cookies.entrySet()) {
            if (header.length() != 0) header.append("; ");
            header.append(entry.getKey()).append('=').append(entry.getValue());
        }
        // Names and values were restricted to characters that need no JSON escaping.
        String json = "{\"schema\":1,\"host\":\"facebook.com\",\"account\":\"" + accountId
                + "\",\"cookie\":\"" + header + "\"}";
        // Java strings cannot be wiped; only the returned buffer is caller-clearable.
        return json.getBytes(StandardCharsets.UTF_8);
    }

    private static boolean isRequired(String name) {
        for (String required : REQUIRED) if (required.equals(name)) return true;
        return false;
    }

    private static boolean validName(String name) {
        if (name.isEmpty() || name.length() > MAX_NAME_CHARS) return false;
        for (int i = 0; i < name.length(); i++) {
            char c = name.charAt(i);
            if (!(c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '_' || c == '-' || c == '.'))
                return false;
        }
        return true;
    }

    /** RFC 6265 cookie-octets, excluding characters that would need JSON escaping. */
    private static boolean validValue(String value) {
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            if (c < 0x21 || c > 0x7e || c == '"' || c == ',' || c == ';' || c == '\\') return false;
        }
        return true;
    }

    /** Nonzero decimal that fits an unsigned 64-bit Meta account ID. */
    static boolean decimalAccount(String value) {
        if (value == null || value.isEmpty() || value.length() > 20) return false;
        boolean nonzero = false;
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            if (c < '0' || c > '9') return false;
            if (c != '0') nonzero = true;
        }
        if (!nonzero) return false;
        return value.length() < 20 || value.compareTo("18446744073709551615") <= 0;
    }

    @Override public String toString() { return "WebSessionCookies[redacted, " + cookies.size() + " cookies]"; }
}
