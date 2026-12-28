package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Bitmap;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.Message;
import android.os.SystemClock;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.CookieManager;
import android.webkit.PermissionRequest;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceError;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import org.json.JSONObject;

/**
 * The browser that carries one call, in the process of calls only. Nobody sees its pages.
 *
 * <p>For a call to someone it opens the call page. A call from someone rings in Messenger's own page, which must
 * be open for that: it answers the caller and opens the call page itself, in a second window. So
 * {@link CallRingingService} opens this browser as soon as a call rings, and the call screen takes it over.
 */
final class CallBrowser {
    interface Listener {
        /** What the call page shows now. */
        void read(CallPage.Reading now);
        void over(String why);
    }

    private static final long LOOK_MS = 400, OPENING_MS = 60_000, JOINING_MS = 30_000, DECLINING_MS = 25_000, SAYING_MS = 1_200;
    /** As the page is asked for elsewhere: a phone's browser is sent to Messenger instead. */
    private static final String AGENT = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";

    /** One at a time, and none after it in the same process: what the browser holds in memory goes with that. */
    private static CallBrowser only;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable look = this::look;
    private final Context context;
    private final String account, peer;
    private final boolean incoming, video;
    /** The page that carries the call, and Messenger's own one, where a call from someone rang. */
    private WebView call, rang;
    /** Hears the ring before Messenger's page is up, until it has or that rang by itself. */
    private WebView ear;
    private ViewGroup place;
    private Listener listener;
    private String failed;
    private Runnable declined;
    private CallPage.Phase phase = CallPage.Phase.OPENING;
    private boolean answered, accepted, started, closed, camera;
    /** {@code res/raw/call_video.js}. */
    private final String pictures;
    private long since;

    /** The browser of the one call of this process, opened if it is not yet. Null if it can't be. */
    static CallBrowser open(Context context, String account, String peer, boolean incoming, boolean video) {
        if (only != null) return only.closed || !only.peer.equals(peer) || only.incoming != incoming ? null : only;
        Context app = context.getApplicationContext();
        if (!new CallProfile(app.getDataDir(), app.getCacheDir(), app.getNoBackupFilesDir()).open(account)) return null;
        if (Build.VERSION.SDK_INT >= 28) try { WebView.setDataDirectorySuffix(CallProfile.NAME); } catch (IllegalStateException used) { return null; }
        return only = new CallBrowser(app, account, peer, incoming, video);
    }

    /** Whether one was opened and no screen has taken it. */
    static boolean unused() { return only != null && only.listener == null; }

    static boolean decline(Runnable done) {
        if (only == null || only.closed || only.answered || !only.incoming || only.declined != null) return false;
        only.refuse(done);
        return true;
    }

    static void closeOnly(Runnable then) { if (only == null) then.run(); else only.close(then); }

    private CallBrowser(Context app, String account, String peer, boolean incoming, boolean video) {
        context = app;
        this.account = account;
        this.peer = peer;
        this.incoming = incoming;
        this.video = video;
        pictures = script(app);
        since = SystemClock.elapsedRealtime();
        new Thread(() -> {
            String cookies = null;
            try (NativeSessionStore.Candidate saved = NativeSessionStore.forWebSession(app).readCandidate(account)) {
                if (saved != null) {
                    byte[] bytes = saved.takeBytes();
                    cookies = new JSONObject(new String(bytes, StandardCharsets.UTF_8)).getString("cookie");
                    Arrays.fill(bytes, (byte) 0);
                }
            } catch (Exception unreadable) { /* Told below. */ }
            String session = cookies;
            main.post(() -> {
                if (closed) return;
                if (session == null) fail("Couldn’t start the call"); else load(session);
            });
        }, "call-session").start();
    }

    /** From here on the pages are laid out under the screen, since a hidden page is slowed down. */
    void show(ViewGroup under, Listener screen) {
        place = under;
        listener = screen;
        for (WebView window : new WebView[]{rang, call}) if (window != null) put(window);
        if (failed != null) screen.over(failed);
    }

    /** The screen goes, and the browser stays for {@link CallRingingService}. */
    void leave() {
        listener = null;
        place = null;
        if (rang == null) return;
        ((ViewGroup) rang.getParent()).removeView(rang);
        put(rang);
    }

    /** The call was answered, or is ours: from now on the page may hear the microphone. */
    void answer() {
        answered = true;
        since = SystemClock.elapsedRealtime();
    }

    /**
     * Tells the caller no, which the page can only do once it rings too. {@code done} runs after that, or when it
     * was not to be.
     */
    private void refuse(Runnable done) {
        declined = done;
        if (failed != null) done.run(); else main.postDelayed(done, DECLINING_MS);
    }

    /** Whether the page may use the camera from now on. It still has to be turned on. */
    void camera(boolean allowed) {
        camera = allowed;
        run("window.pigeonVideo&&pigeonVideo.allow(" + allowed + ")");
    }

    /** To the camera on the other side of the phone. */
    void flip() { run("window.pigeonVideo&&pigeonVideo.flip()"); }

    /** How much at the top and the bottom is drawn over, in the page's own units. */
    void edges(int top, int bottom) { run("window.pigeonVideo&&pigeonVideo.edges(" + top + "," + bottom + ")"); }

    private void run(String script) { if (call != null) call.evaluateJavascript(script, null); }

    private static String script(Context context) {
        int file = context.getResources().getIdentifier("call_video", "raw", context.getPackageName());
        try (java.io.InputStream in = context.getResources().openRawResource(file)) {
            java.io.ByteArrayOutputStream all = new java.io.ByteArrayOutputStream();
            byte[] part = new byte[8192];
            for (int read; (read = in.read(part)) > 0; ) all.write(part, 0, read);
            return new String(all.toByteArray(), StandardCharsets.UTF_8);
        } catch (java.io.IOException | RuntimeException missing) { return ""; }
    }

    void tap(CallPage.Tap what) { if (call != null) call.evaluateJavascript(CallPage.tap(what), null); }

    /** The call is over. The page may still have to say so to the other side, but starts nothing any more. */
    void stop() {
        main.removeCallbacks(look);
        if (phase == CallPage.Phase.OPENING && call != null) call.loadUrl("about:blank"); else tap(CallPage.Tap.END);
        phase = CallPage.Phase.ENDED;
    }

    /**
     * Erases the session, which is kept nowhere but where it was, then runs {@code then}. The browser's other
     * data stays: see {@link CallProfile}.
     */
    void close(Runnable then) {
        if (closed) return;
        closed = true;
        listener = null;
        main.removeCallbacksAndMessages(null);
        for (WebView window : new WebView[]{call, rang, ear}) if (window != null) {
            if (window.getParent() != null) ((ViewGroup) window.getParent()).removeView(window);
            window.destroy();
        }
        call = rang = ear = null;
        CookieManager jar = CookieManager.getInstance();
        jar.removeAllCookies(done -> {
            jar.flush();
            then.run();
        });
    }

    private void fail(String why) {
        if (closed || failed != null) return;
        failed = why;
        main.removeCallbacks(look);
        if (declined != null) { main.removeCallbacks(declined); declined.run(); return; }
        if (listener != null) listener.over(why);
    }

    private void load(String cookies) {
        WebView first = window();
        if (incoming) { rang = first; ear = window(); } else call = first;
        put(first);
        CookieManager jar = CookieManager.getInstance();
        jar.setAcceptCookie(true);
        String[] all = cookies.split("; ");
        int[] left = {all.length};
        for (String cookie : all) jar.setCookie(CallPage.HOME, cookie + "; Domain=.facebook.com; Path=/; Secure", stored -> {
            // The page opens signed in, or Meta asks for a password.
            if (--left[0] != 0 || closed) return;
            if (incoming) {
                ear.loadDataWithBaseURL(CallPage.HOME, CallPage.listens(account, peer), "text/html", "utf-8", null);
                first.loadUrl(CallPage.rings(peer));
            }
            else first.loadDataWithBaseURL(CallPage.HOME, new CallPage(peer, video).before(), "text/html", "utf-8", null);
        });
        main.postDelayed(look, LOOK_MS);
    }

    private WebView window() {
        WebView window = new Behind(context);
        window.setFocusable(false);
        WebSettings settings = window.getSettings();
        settings.setJavaScriptEnabled(true); // The page is a program.
        settings.setDomStorageEnabled(true);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        settings.setMediaPlaybackRequiresUserGesture(false);
        settings.setUserAgentString(AGENT);
        settings.setSupportMultipleWindows(true);
        settings.setJavaScriptCanOpenWindowsAutomatically(incoming);
        CookieManager.getInstance().setAcceptThirdPartyCookies(window, false);
        window.setWebViewClient(new Client());
        window.setWebChromeClient(new WebChromeClient() {
            @Override public void onPermissionRequest(PermissionRequest request) {
                java.util.List<String> given = new java.util.ArrayList<>();
                if (answered && WebSessionLoginActivity.allowedNavigation(request.getOrigin())) for (String one : request.getResources())
                    if (one.equals(PermissionRequest.RESOURCE_AUDIO_CAPTURE) || camera && one.equals(PermissionRequest.RESOURCE_VIDEO_CAPTURE)) given.add(one);
                if (given.isEmpty()) request.deny(); else request.grant(given.toArray(new String[0]));
            }
            /** Nothing, where a picture has not come yet. */
            @Override public Bitmap getDefaultVideoPoster() { return Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888); }
            /** The page that rang opens the call's, once. */
            @Override public boolean onCreateWindow(WebView from, boolean dialog, boolean tapped, Message result) {
                if (from != rang || call != null || !accepted || declined != null || closed) return false;
                call = window();
                put(call);
                since = SystemClock.elapsedRealtime();
                ((WebView.WebViewTransport) result.obj).setWebView(call);
                result.sendToTarget();
                return true;
            }
            @Override public void onCloseWindow(WebView window) { if (window == call) fail("Call ended"); }
        });
        return window;
    }

    private void put(WebView window) {
        if (place != null) {
            // Under the screen's own, but over the page that rang, which asks for a PIN and more.
            place.addView(window, place.getChildCount() - 1, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
            return;
        }
        android.util.DisplayMetrics screen = context.getResources().getDisplayMetrics();
        window.measure(View.MeasureSpec.makeMeasureSpec(screen.widthPixels, View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec(screen.heightPixels, View.MeasureSpec.EXACTLY));
        window.layout(0, 0, screen.widthPixels, screen.heightPixels);
    }

    /** The page is worked by the call screen, so nothing reads it out or steps into it. */
    private static final class Behind extends WebView {
        Behind(Context context) {
            super(context);
            setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
        }
        @Override public android.view.accessibility.AccessibilityNodeProvider getAccessibilityNodeProvider() { return null; }
    }

    private final class Client extends WebViewClient {
        @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
            return !WebSessionLoginActivity.allowedNavigation(request.getUrl());
        }
        @Override public void onPageStarted(WebView view, String url, Bitmap icon) {
            if (view == call) watch();
            if (view == rang) view.evaluateJavascript(CallPage.HEARS, null);
            if (url != null && url.startsWith("https:") && WebSessionLoginActivity.inSignInFlow(url)) fail("Couldn’t start the call");
        }
        @Override public void onReceivedError(WebView view, WebResourceRequest request, WebResourceError error) {
            if (request.isForMainFrame()) fail("Couldn’t connect");
        }
        @Override public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
            fail("Call ended");
            return true;
        }
    }

    /** Reads the page a few times a second for as long as the call lasts. */
    private void look() {
        if (closed || failed != null) return;
        if (ear != null) ear.evaluateJavascript(CallPage.HEARD, json -> {
            String ring = CallPage.ring(json);
            if (closed || ear == null || ring == null) return;
            rang.evaluateJavascript(ring, null);
            deafen();
        });
        WebView window = call == null ? rang : call;
        if (window == call) watch();
        if (window == call || (answered || declined != null) && !accepted) window.evaluateJavascript(CallPage.LOOK, json -> {
            if (!closed && phase != CallPage.Phase.ENDED) seen(window, CallPage.read(json, phase));
        });
        long waited = answered ? SystemClock.elapsedRealtime() - since : 0;
        // The one who called may be gone before this side came in.
        if (phase == CallPage.Phase.OPENING && waited > OPENING_MS || incoming && phase == CallPage.Phase.CALLING && waited > JOINING_MS) {
            tap(CallPage.Tap.END);
            fail("Couldn’t connect");
            return;
        }
        main.postDelayed(look, LOOK_MS);
    }

    /** Once in every page, however often it is run. */
    private void watch() {
        call.evaluateJavascript(CallPage.WATCH, null);
        WebView window = call;
        window.evaluateJavascript("!!window.pigeonVideo", there -> {
            if (closed || "true".equals(there)) return;
            window.evaluateJavascript(pictures + ";window.pigeonVideo&&pigeonVideo.allow(" + camera + ")", null);
        });
    }

    private void deafen() {
        if (ear != null) ear.destroy();
        ear = null;
    }

    private void seen(WebView window, CallPage.Reading now) {
        if (window != call) {
            if (now.rings && !accepted) {
                accepted = true;
                deafen();
                rang.evaluateJavascript(CallPage.tap(declined == null ? CallPage.Tap.ACCEPT : CallPage.Tap.DECLINE), null);
                if (declined != null) { main.removeCallbacks(declined); main.postDelayed(declined, SAYING_MS); }
            }
            return;
        }
        if (now.start && !started) { started = true; tap(CallPage.Tap.START); }
        phase = now.phase;
        if (listener != null) listener.read(now);
    }
}
