package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.CookieManager;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebStorage;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;
import java.util.Arrays;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Signs in on Meta's own web page and keeps only the resulting session cookies, encrypted.
 *
 * <p>The password is typed into Meta's page, never into this app's views, and is never read by
 * this class. There is no JavaScript bridge. Top-level navigation is limited to HTTPS Facebook
 * and Messenger hosts. After capture or cancellation the WebView's cookies and storage are wiped
 * so the only remaining copy is the Keystore-encrypted one.
 */
public final class WebSessionLoginActivity extends Activity {
    static final String EXTRA_ACCOUNT_ID = "org.messengpui.nativeapp.extra.WEB_ACCOUNT_ID";
    static final int RESULT_STORAGE_FAILED = RESULT_FIRST_USER;
    private static final String START_URL = "https://m.facebook.com/login/";
    private static final String COOKIE_URL = "https://www.facebook.com/";

    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private WebView web;
    private ProgressBar progress;
    private FrameLayout frame;
    /** The page in front, to come back to after Android ended the page or this screen. */
    private String page;
    private int crashes;
    private static final String STATE_PAGE = "page";
    private boolean captured;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.WHITE);
        root.setFitsSystemWindows(true);

        LinearLayout bar = new LinearLayout(this);
        bar.setOrientation(LinearLayout.HORIZONTAL);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        int pad = Math.round(12 * getResources().getDisplayMetrics().density);
        bar.setPadding(pad, pad, pad, pad);
        TextView cancel = new TextView(this);
        cancel.setText("Cancel");
        cancel.setTextColor(0xff0064e0);
        cancel.setTextSize(16);
        cancel.setPadding(0, 0, pad, 0);
        cancel.setOnClickListener(v -> cancel());
        TextView title = new TextView(this);
        title.setText("Log in with Facebook");
        title.setTextColor(0xff050505);
        title.setTextSize(16);
        bar.addView(cancel);
        bar.addView(title);
        root.addView(bar, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        progress = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        progress.setIndeterminate(true);
        root.addView(progress, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Math.round(4 * getResources().getDisplayMetrics().density)));

        frame = new FrameLayout(this);
        root.addView(frame, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        setContentView(root);
        openBrowser();

        String before = state == null ? null : state.getString(STATE_PAGE);
        if (before != null && allowedNavigation(Uri.parse(before))) {
            // Android ended the app in the middle of a login, as while a code is read elsewhere. It goes on there.
            page = before;
            web.loadUrl(before);
            return;
        }
        // Start from a clean jar so a previous, uncaptured session can never be adopted.
        wipeBrowserState(() -> { if (web != null) web.loadUrl(START_URL); });
    }

    private void openBrowser() {
        web = new WebView(this);
        frame.addView(web, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        WebSettings settings = web.getSettings();
        settings.setJavaScriptEnabled(true); // Meta's login page requires script.
        settings.setDomStorageEnabled(true);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setSupportMultipleWindows(false);
        settings.setJavaScriptCanOpenWindowsAutomatically(false);
        settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        settings.setSafeBrowsingEnabled(true);
        CookieManager cookies = CookieManager.getInstance();
        cookies.setAcceptCookie(true);
        cookies.setAcceptThirdPartyCookies(web, false);
        web.setWebViewClient(new Client());
    }

    @Override protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        if (!captured && page != null) state.putString(STATE_PAGE, page);
    }

    /** The page's own process ended, for want of memory or by a fault. The app goes on, and so does the login. */
    private void browserGone(WebView gone) {
        if (gone != web) return;
        frame.removeView(gone);
        gone.destroy();
        web = null;
        if (captured) return; // The cookies are read already, or the screen is closing.
        if (++crashes > 2) { cancel(); return; }
        openBrowser();
        web.loadUrl(page == null ? START_URL : page);
    }

    @Override public void onBackPressed() {
        if (web != null && web.canGoBack() && !captured) web.goBack(); else cancel();
    }

    @Override protected void onDestroy() {
        if (web != null) {
            web.stopLoading();
            web.setWebViewClient(new WebViewClient());
            ((ViewGroup) web.getParent()).removeView(web);
            web.destroy();
            web = null;
        }
        worker.shutdown();
        super.onDestroy();
    }

    private void cancel() {
        if (captured) return;
        captured = true;
        wipeBrowserState(() -> { setResult(RESULT_CANCELED); finish(); });
    }

    /** Meta's sign-in, security-check and recovery pages; the session is not final while one is open. */
    private static final String[] SIGN_IN_FLOW_PATHS = {
        "/login", "/checkpoint", "/two_step_verification", "/two_factor", "/recover",
        "/auth_platform", "/confirmemail", "/device-based",
    };

    /** True while {@code url} is still part of Meta's sign-in flow, or cannot be read. */
    static boolean inSignInFlow(String url) {
        if (url == null) return true;
        String path;
        try { path = new java.net.URI(url).getPath(); }
        catch (java.net.URISyntaxException unreadable) { return true; }
        if (path == null || path.isEmpty()) return path == null;
        path = path.toLowerCase(Locale.ROOT);
        for (String prefix : SIGN_IN_FLOW_PATHS) {
            if (path.equals(prefix) || path.startsWith(prefix + "/") || path.startsWith(prefix + ".")) return true;
        }
        return false;
    }

    /**
     * Called after every main-frame navigation; captures exactly once. Cookies can appear before a
     * two-factor or "was this you?" step finishes, so capture waits until the user has left those pages.
     */
    private void checkSignedIn(String url) {
        if (captured || web == null || url == null || !allowedNavigation(Uri.parse(url)) || inSignInFlow(url)) return;
        String header = CookieManager.getInstance().getCookie(COOKIE_URL);
        if (!WebSessionCookies.looksSignedIn(header)) return;
        captured = true;
        web.stopLoading();
        web.setVisibility(View.INVISIBLE);
        progress.setVisibility(View.VISIBLE);
        final WebSessionCookies session;
        try { session = WebSessionCookies.parse(header); }
        catch (WebSessionCookies.Invalid rejected) { finishWithStorageFailure(); return; }
        final java.io.File directory = getNoBackupFilesDir();
        final int slot = Accounts.read(directory).slotFor(session.accountId());
        // A call that came meanwhile belongs to the account that is open. The new one waits in the list.
        final boolean opens = !CallBar.busy();
        final NativeSessionStore store = NativeSessionStore.forWebSession(getApplicationContext(), slot);
        worker.execute(() -> {
            byte[] bytes = session.toStoredBytes();
            boolean saved;
            try {
                // Each account has a slot of its own, so this never takes the place of another one's login.
                store.saveCandidate(session.accountId(), bytes);
                Accounts.add(directory, session.accountId(), slot, opens);
                saved = true;
            } catch (NativeSessionStore.StoreException failed) {
                saved = false;
            } finally {
                Arrays.fill(bytes, (byte) 0);
            }
            final boolean ok = saved;
            main.post(() -> wipeBrowserState(() -> {
                if (ok) {
                    setResult(RESULT_OK, new Intent().putExtra(EXTRA_ACCOUNT_ID, session.accountId()));
                } else {
                    setResult(RESULT_STORAGE_FAILED);
                }
                finish();
            }));
        });
    }

    private void finishWithStorageFailure() {
        wipeBrowserState(() -> { setResult(RESULT_STORAGE_FAILED); finish(); });
    }

    private void wipeBrowserState(Runnable then) {
        if (web != null) {
            web.clearHistory();
            web.clearCache(true);
            web.clearFormData();
        }
        WebStorage.getInstance().deleteAllData();
        CookieManager cookies = CookieManager.getInstance();
        cookies.removeAllCookies(removed -> {
            cookies.flush();
            main.post(then);
        });
    }

    static boolean allowedNavigation(Uri uri) {
        if (uri == null || !"https".equals(uri.getScheme())) return false;
        String host = uri.getHost();
        if (host == null) return false;
        host = host.toLowerCase(Locale.ROOT);
        return host.equals("facebook.com") || host.endsWith(".facebook.com")
                || host.equals("messenger.com") || host.endsWith(".messenger.com");
    }

    private final class Client extends WebViewClient {
        @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
            // Block, rather than hand off, any navigation outside Meta's sign-in hosts.
            return captured || !allowedNavigation(request.getUrl());
        }
        @Override public void onPageStarted(WebView view, String url, Bitmap favicon) {
            if (!captured) progress.setVisibility(View.VISIBLE);
            Uri uri = url == null ? null : Uri.parse(url);
            if (allowedNavigation(uri)) page = url;
            // A form sent to another host never reaches the method above.
            else if (!captured && uri != null && ("http".equals(uri.getScheme()) || "https".equals(uri.getScheme()))) {
                view.stopLoading();
                progress.setVisibility(View.GONE);
                return;
            }
            checkSignedIn(url);
        }
        @Override public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
            browserGone(view);
            return true;
        }
        @Override public void onPageFinished(WebView view, String url) {
            if (!captured) progress.setVisibility(View.GONE);
            checkSignedIn(url);
        }
        @Override public void doUpdateVisitedHistory(WebView view, String url, boolean reload) {
            checkSignedIn(url);
        }
    }
}
