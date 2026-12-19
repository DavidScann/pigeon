package org.messengpui.nativeapp;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;

/** Synthetic cookie headers only. No network, WebView or Android runtime is involved. */
public final class WebSessionCookiesTest {
    private static int checks;
    private static final String SIGNED_IN =
            "datr=synthetic-datr; sb=synthetic-sb; c_user=100000000000001; xs=12%3Asynthetic%3A2%3A1700000000; fr=synthetic-fr";

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static void rejects(String header, WebSessionCookies.Failure expected) {
        try {
            WebSessionCookies.parse(header);
            throw new AssertionError("accepted " + expected);
        } catch (WebSessionCookies.Invalid rejected) {
            check(rejected.failure == expected, "failure " + expected + " got " + rejected.failure);
            check(!rejected.getMessage().contains("synthetic"), "no value in message");
        }
    }

    public static void main(String[] args) throws Exception {
        WebSessionCookies session = WebSessionCookies.parse(SIGNED_IN);
        check(session.accountId().equals("100000000000001"), "account");
        check(!session.toString().contains("synthetic") && !session.toString().contains("100000000000001"), "redacted toString");
        String stored = new String(session.toStoredBytes(), StandardCharsets.UTF_8);
        check(stored.startsWith("{\"schema\":1,\"host\":\"facebook.com\",\"account\":\"100000000000001\",\"cookie\":\""), "stored prefix");
        check(stored.contains("c_user=100000000000001; xs=12%3Asynthetic%3A2%3A1700000000"), "stored canonical header");
        check(WebSessionCookies.looksSignedIn(SIGNED_IN), "signed in");

        // Pre-login jars hold datr but no c_user/xs.
        check(!WebSessionCookies.looksSignedIn("datr=synthetic-datr; sb=synthetic-sb"), "logged out jar");
        check(!WebSessionCookies.looksSignedIn(null), "null jar");
        rejects("", WebSessionCookies.Failure.EMPTY);
        rejects("datr=a; xs=b", WebSessionCookies.Failure.MISSING_REQUIRED);
        rejects("datr=a; xs=b; c_user=", WebSessionCookies.Failure.MISSING_REQUIRED);
        rejects("datr=a; xs=b; c_user=0", WebSessionCookies.Failure.INVALID_ACCOUNT);
        rejects("datr=a; xs=b; c_user=12ab", WebSessionCookies.Failure.INVALID_ACCOUNT);
        rejects("datr=a; xs=b; c_user=18446744073709551616", WebSessionCookies.Failure.INVALID_ACCOUNT);
        check(WebSessionCookies.decimalAccount("18446744073709551615"), "u64 max");
        rejects("datr=a; xs=b; c_user=1; =x", WebSessionCookies.Failure.MALFORMED);
        rejects("datr=a; xs=b; c_user=1; bad name=x", WebSessionCookies.Failure.MALFORMED);
        rejects("datr=a; xs=\"quoted\"; c_user=1", WebSessionCookies.Failure.MALFORMED);
        rejects("datr=a; xs=b\\c; c_user=1", WebSessionCookies.Failure.MALFORMED);

        // Host and domain scoped copies: identical collapse, conflicting session values fail.
        check(WebSessionCookies.parse("datr=a; xs=b; c_user=1; xs=b").accountId().equals("1"), "identical duplicate");
        check(WebSessionCookies.parse("datr=a; xs=b; c_user=1; wd=1; wd=2").accountId().equals("1"), "optional duplicate");
        rejects("datr=a; xs=b; c_user=1; xs=c", WebSessionCookies.Failure.CONFLICT);
        rejects("datr=a; xs=b; c_user=1; c_user=2", WebSessionCookies.Failure.CONFLICT);

        // Capture waits while Meta's sign-in, security-check or recovery pages are open.
        for (String flow : new String[] {
                "https://m.facebook.com/login/", "https://m.facebook.com/login.php?next=x",
                "https://m.facebook.com/login/save-device/", "https://www.facebook.com/checkpoint/?next",
                "https://m.facebook.com/two_step_verification/two_factor/", "https://m.facebook.com/recover/initiate/",
                "https://m.facebook.com/auth_platform/codesubmit/", "https://m.facebook.com/LOGIN/",
                null, "not a url", "about:blank"}) {
            check(WebSessionLoginActivity.inSignInFlow(flow), "in sign-in flow " + flow);
        }
        for (String done : new String[] {
                "https://m.facebook.com/", "https://m.facebook.com", "https://m.facebook.com/home.php",
                "https://m.facebook.com/?_rdr", "https://m.facebook.com/messages/", "https://m.facebook.com/loginhelp-faq/"}) {
            check(!WebSessionLoginActivity.inSignInFlow(done), "left sign-in flow " + done);
        }

        StringBuilder many = new StringBuilder("datr=a; xs=b; c_user=1");
        for (int i = 0; i < WebSessionCookies.MAX_COOKIES; i++) many.append("; k").append(i).append("=v");
        rejects(many.toString(), WebSessionCookies.Failure.TOO_LARGE);
        StringBuilder huge = new StringBuilder("datr=a; xs=");
        while (huge.length() <= WebSessionCookies.MAX_HEADER_CHARS) huge.append('x');
        rejects(huge.append("; c_user=1").toString(), WebSessionCookies.Failure.TOO_LARGE);

        checkSeparateKeyNamespaces();
        System.out.println("WebSessionCookiesTest passed " + checks + " checks");
    }

    /** The web store must neither see nor retire keys owned by the native candidate store. */
    private static void checkSeparateKeyNamespaces() throws Exception {
        Path root = Files.createTempDirectory("messengpui-web-session-host");
        Map<String, SecretKey> shared = new HashMap<>();
        NativeSessionStore.Keys keys = new NativeSessionStore.Keys() {
            public SecretKey create(String alias) throws Exception {
                KeyGenerator generator = KeyGenerator.getInstance("AES");
                generator.init(256);
                SecretKey key = generator.generateKey();
                shared.put(alias, key);
                return key;
            }
            public SecretKey get(String alias) { return shared.get(alias); }
            public List<String> aliases() { return new ArrayList<>(shared.keySet()); }
            public void delete(String alias) { shared.remove(alias); }
        };
        NativeSessionStore.Publication publication = new NativeSessionStore.Publication() {
            public void replace(Path temporary, Path target) throws Exception {
                Files.move(temporary, target, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
            }
            public void syncDirectory(Path directory) { }
        };
        NativeSessionStore nativeStore = new NativeSessionStore(root.resolve("native"), "fixture.app", keys, publication);
        NativeSessionStore webStore = new NativeSessionStore(root.resolve("web"), "fixture.app/web-session",
                "messengpui.web.session.v1.", keys, publication);
        nativeStore.saveCandidate("100000000000001", "native-fixture".getBytes(StandardCharsets.UTF_8));
        webStore.saveCandidate("100000000000002", "web-fixture".getBytes(StandardCharsets.UTF_8));
        webStore.saveCandidate("100000000000002", "web-fixture-2".getBytes(StandardCharsets.UTF_8));
        try (NativeSessionStore.Candidate fromNative = nativeStore.readCandidate();
             NativeSessionStore.Candidate fromWeb = webStore.readCandidate()) {
            check(fromNative != null && fromNative.accountId().equals("100000000000001"), "native survives web writes");
            check(new String(fromNative.takeBytes(), StandardCharsets.UTF_8).equals("native-fixture"), "native bytes");
            check(fromWeb != null && fromWeb.accountId().equals("100000000000002"), "web account");
            check(new String(fromWeb.takeBytes(), StandardCharsets.UTF_8).equals("web-fixture-2"), "web bytes");
        }
        long nativeKeys = shared.keySet().stream().filter(a -> a.startsWith("messengpui.native.session.v1.")).count();
        long webKeys = shared.keySet().stream().filter(a -> a.startsWith("messengpui.web.session.v1.")).count();
        check(nativeKeys == 1 && webKeys == 1, "one live key per namespace");
    }
}
