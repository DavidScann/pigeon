package org.messengpui.nativeapp;

import android.Manifest;
import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Outline;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.LayerDrawable;
import android.graphics.drawable.RippleDrawable;
import android.content.res.ColorStateList;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.PowerManager;
import android.os.SystemClock;
import android.view.Gravity;
import android.view.HapticFeedbackConstants;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewOutlineProvider;
import android.view.WindowManager;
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
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import org.json.JSONObject;

/**
 * A voice call with one person. This app draws the screen; Meta's own call page, signed in with this
 * session, carries the call behind it (see {@link CallPage}). Leaving the screen keeps the call, under
 * {@link CallService}.
 *
 * <p>It runs in a process of its own, which is gone when the call is over, with browser data of its own, of
 * which {@link CallProfile} says what stays.
 */
public final class CallActivity extends Activity {
    static final String EXTRA_ACCOUNT = "account", EXTRA_PEER = "peer", EXTRA_THREAD = "thread", EXTRA_NAME = "name";
    private static final int ASK_MICROPHONE = 1;
    private static final long LOOK_MS = 400, OPENING_MS = 45_000, FAREWELL_MS = 1_200;
    /** As the page is asked for elsewhere: a phone's browser is sent to Messenger instead. */
    private static final String AGENT = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";
    private static final int GROUND = 0xff16181c, INK = 0xffffffff, QUIET = 0xffb8bcc4, KEY = 0xff34383f, RED = 0xffe53935;

    /** The call under way in this process, for {@link CallService}. */
    static CallActivity current;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable look = this::look;
    private CallPage page;
    private CallPage.Phase phase = CallPage.Phase.OPENING;
    private CallAudio audio;
    private PowerManager.WakeLock nearEar;
    private WebView web;
    private FrameLayout root;
    private TextView status, mute, speaker;
    private boolean started, muted, loud, closing;
    private long opened, talkingSince;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        String peer = getIntent().getStringExtra(EXTRA_PEER);
        // One that Android closed for want of memory is over. It never calls again by itself.
        if (state != null || current != null || CallHandoff.links(peer).isEmpty()) { finish(); return; }
        current = this;
        page = new CallPage(peer);
        setVolumeControlStream(android.media.AudioManager.STREAM_VOICE_CALL);
        getWindow().setStatusBarColor(GROUND);
        getWindow().setNavigationBarColor(GROUND);
        getWindow().getDecorView().setSystemUiVisibility(0);
        draw(getIntent().getStringExtra(EXTRA_NAME));
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) begin();
        else requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, ASK_MICROPHONE);
    }

    @Override public void onRequestPermissionsResult(int request, String[] names, int[] results) {
        if (request != ASK_MICROPHONE || closing || web != null) return;
        if (results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED) begin();
        else over("Allow the microphone to call");
    }

    private void begin() {
        opened = SystemClock.elapsedRealtime();
        String account = String.valueOf(getIntent().getStringExtra(EXTRA_ACCOUNT));
        if (!new CallProfile(getDataDir(), getCacheDir(), getNoBackupFilesDir()).open(account)) { over("Couldn’t start the call"); return; }
        if (Build.VERSION.SDK_INT >= 28) try { WebView.setDataDirectorySuffix(CallProfile.NAME); } catch (IllegalStateException again) { /* Set already. */ }
        if (!CallService.start(this, name())) { over("Couldn’t start the call"); return; }
        audio = new CallAudio(this);
        audio.begin();
        PowerManager power = getSystemService(PowerManager.class);
        if (power.isWakeLockLevelSupported(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK)) {
            nearEar = power.newWakeLock(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK, "pigeon:call");
            nearEar.setReferenceCounted(false);
        }
        loud(false);
        Context app = getApplicationContext();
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
                if (closing) return;
                if (session == null) over("Couldn’t start the call"); else open(session);
            });
        }, "call-session").start();
    }

    private void open(String cookies) {
        web = new Behind(this);
        // Under the app's own screen, but laid out: a hidden page is slowed down.
        root.addView(web, 0, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        web.setFocusable(false);
        WebSettings settings = web.getSettings();
        settings.setJavaScriptEnabled(true); // The page is a program.
        settings.setDomStorageEnabled(true);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        settings.setMediaPlaybackRequiresUserGesture(false);
        settings.setUserAgentString(AGENT);
        web.setWebViewClient(new Client());
        web.setWebChromeClient(new WebChromeClient() {
            @Override public void onPermissionRequest(PermissionRequest request) {
                boolean voice = WebSessionLoginActivity.allowedNavigation(request.getOrigin())
                        && Arrays.asList(request.getResources()).contains(PermissionRequest.RESOURCE_AUDIO_CAPTURE);
                if (voice) request.grant(new String[]{PermissionRequest.RESOURCE_AUDIO_CAPTURE}); else request.deny();
            }
        });
        CookieManager jar = CookieManager.getInstance();
        jar.setAcceptCookie(true);
        jar.setAcceptThirdPartyCookies(web, false);
        String[] all = cookies.split("; ");
        int[] left = {all.length};
        for (String cookie : all) jar.setCookie(CallPage.HOME, cookie + "; Domain=.facebook.com; Path=/; Secure", stored -> {
            // The page opens signed in, or Meta asks for a password.
            if (--left[0] == 0 && web != null && !closing) web.loadDataWithBaseURL(CallPage.HOME, page.before(), "text/html", "utf-8", null);
        });
        main.postDelayed(look, LOOK_MS);
    }

    /** The page is worked by this screen, so nothing reads it out or steps into it. */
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
            view.evaluateJavascript(CallPage.WATCH, null);
            if (url != null && url.startsWith("https:") && WebSessionLoginActivity.inSignInFlow(url)) over("Couldn’t start the call");
        }
        @Override public void onReceivedError(WebView view, WebResourceRequest request, WebResourceError error) {
            if (request.isForMainFrame()) over("Couldn’t connect");
        }
        @Override public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
            over("Call ended");
            return true;
        }
    }

    /** Reads the page, a few times a second for as long as the call lasts. */
    private void look() {
        if (closing || web == null) return;
        web.evaluateJavascript(CallPage.WATCH, null);
        web.evaluateJavascript(CallPage.LOOK, json -> { if (!closing) seen(CallPage.read(json, phase)); });
        if (phase == CallPage.Phase.OPENING && SystemClock.elapsedRealtime() - opened > OPENING_MS) { over("Couldn’t connect"); return; }
        main.postDelayed(look, LOOK_MS);
    }

    private void seen(CallPage.Reading now) {
        if (now.start && !started) { started = true; tap(CallPage.Tap.START); }
        if (now.phase == CallPage.Phase.ENDED) { over(now.reason == null ? "Call ended" : now.reason); return; }
        if (now.phase == CallPage.Phase.TALKING && talkingSince == 0) {
            talkingSince = SystemClock.elapsedRealtime();
            CallService.talking(this, name(), System.currentTimeMillis());
        }
        phase = now.phase;
        // The page has the last word on what is heard, whatever was tapped.
        if (phase == CallPage.Phase.TALKING || phase == CallPage.Phase.CALLING) shown(mute, muted = now.muted);
        status.setText(phase == CallPage.Phase.OPENING ? "Connecting…" : phase == CallPage.Phase.CALLING ? "Calling…"
                : CallPage.length(SystemClock.elapsedRealtime() - talkingSince));
    }

    private void tap(CallPage.Tap what) { if (web != null) web.evaluateJavascript(CallPage.tap(what), null); }

    /** Ends the call from here: the page tells the other person, then goes. */
    void hangUp() {
        if (closing) return;
        tap(CallPage.Tap.END);
        over("Call ended");
    }

    private void over(String why) {
        if (closing) return;
        closing = true;
        phase = CallPage.Phase.ENDED;
        main.removeCallbacks(look);
        status.setText(why);
        status.announceForAccessibility(why);
        mute.setEnabled(false);
        speaker.setEnabled(false);
        if (nearEar != null && nearEar.isHeld()) nearEar.release();
        main.postDelayed(this::finish, why.equals("Call ended") ? FAREWELL_MS : 2 * FAREWELL_MS);
    }

    private void loud(boolean on) {
        loud = on;
        shown(speaker, on);
        if (audio != null) audio.speaker(on);
        if (nearEar == null) return;
        if (on) nearEar.release(); else if (!closing) nearEar.acquire();
    }

    @Override public void onBackPressed() { if (closing || page == null) super.onBackPressed(); else moveTaskToBack(true); }

    @Override protected void onDestroy() {
        super.onDestroy();
        if (current != this) return;
        closing = true;
        main.removeCallbacksAndMessages(null);
        if (nearEar != null && nearEar.isHeld()) nearEar.release();
        if (audio != null) audio.end();
        CallService.stop(this);
        if (web == null) { gone(); return; } // Browser data untouched, and not this process's to touch.
        root.removeView(web);
        web.destroy();
        web = null;
        // The session is kept nowhere but where it was, and the browser's memory goes with the process.
        CookieManager jar = CookieManager.getInstance();
        jar.removeAllCookies(done -> {
            jar.flush();
            gone();
        });
    }

    private static void gone() {
        current = null;
        android.os.Process.killProcess(android.os.Process.myPid());
    }

    // ---- the screen ---------------------------------------------------------------------------

    private String name() {
        String name = getIntent().getStringExtra(EXTRA_NAME);
        return name == null || name.trim().isEmpty() ? "Pigeon call" : name.trim();
    }

    private void draw(String name) {
        root = new FrameLayout(this);
        root.setBackgroundColor(GROUND);
        LinearLayout screen = new LinearLayout(this);
        screen.setOrientation(LinearLayout.VERTICAL);
        screen.setGravity(Gravity.CENTER_HORIZONTAL);
        screen.setBackgroundColor(GROUND);
        screen.setClickable(true); // Nothing reaches the page below.
        screen.setPadding(dp(24), 0, dp(24), dp(40));
        root.addView(screen, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        screen.addView(new View(this), new LinearLayout.LayoutParams(1, 0, 2));
        ImageView face = new ImageView(this);
        face.setScaleType(ImageView.ScaleType.CENTER_CROP);
        face.setOutlineProvider(new ViewOutlineProvider() {
            @Override public void getOutline(View view, Outline outline) { outline.setOval(0, 0, view.getWidth(), view.getHeight()); }
        });
        face.setClipToOutline(true);
        AvatarDisk.Entry saved = new AvatarDisk(getCacheDir(), String.valueOf(getIntent().getStringExtra(EXTRA_ACCOUNT)))
                .last(String.valueOf(getIntent().getStringExtra(EXTRA_THREAD)));
        Bitmap picture = saved == null ? null : BitmapFactory.decodeByteArray(saved.jpeg, 0, saved.jpeg.length);
        if (picture != null) face.setImageBitmap(picture);
        else { face.setBackground(round(KEY)); face.setImageDrawable(ChatHeaderIcon.drawable(ChatHeaderIcon.Icon.PERSON, INK)); }
        screen.addView(face, new LinearLayout.LayoutParams(dp(128), dp(128)));
        TextView title = text(name(), 28, INK);
        title.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        title.setMaxLines(2);
        title.setPadding(0, dp(24), 0, dp(6));
        screen.addView(title);
        status = text("Connecting…", 16, QUIET);
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_NONE);
        screen.addView(status);
        screen.addView(new View(this), new LinearLayout.LayoutParams(1, 0, 3));
        LinearLayout keys = new LinearLayout(this);
        keys.setGravity(Gravity.CENTER);
        speaker = key(keys, ChatHeaderIcon.Icon.SPEAKER, "Speaker", KEY, view -> loud(!loud));
        mute = key(keys, ChatHeaderIcon.Icon.MIC_OFF, "Mute", KEY, view -> {
            tap(muted ? CallPage.Tap.UNMUTE : CallPage.Tap.MUTE);
            shown(mute, muted = !muted);
        });
        TextView end = key(keys, ChatHeaderIcon.Icon.HANG_UP, "End call", RED, view -> hangUp());
        end.setContentDescription("End call");
        screen.addView(keys);
        root.setOnApplyWindowInsetsListener((view, insets) -> {
            screen.setPadding(dp(24), insets.getSystemWindowInsetTop(), dp(24), dp(40) + insets.getSystemWindowInsetBottom());
            return insets;
        });
        setContentView(root);
    }

    private TextView text(String words, int sp, int color) {
        TextView view = new TextView(this);
        view.setText(words);
        view.setTextSize(sp);
        view.setTextColor(color);
        view.setGravity(Gravity.CENTER);
        return view;
    }

    private TextView key(LinearLayout keys, ChatHeaderIcon.Icon icon, String label, int fill, View.OnClickListener act) {
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setGravity(Gravity.CENTER_HORIZONTAL);
        TextView button = new TextView(this);
        button.setContentDescription(label);
        button.setTag(icon);
        button.setAccessibilityDelegate(new View.AccessibilityDelegate() {
            @Override public void onInitializeAccessibilityNodeInfo(View host, android.view.accessibility.AccessibilityNodeInfo info) {
                super.onInitializeAccessibilityNodeInfo(host, info);
                info.setClassName("android.widget.Button");
            }
        });
        dress(button, fill, INK);
        button.setOnClickListener(view -> {
            view.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY);
            act.onClick(view);
        });
        column.addView(button, new LinearLayout.LayoutParams(dp(68), dp(68)));
        TextView words = text(label, 13, QUIET);
        words.setPadding(0, dp(8), 0, 0);
        words.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        words.setOnClickListener(view -> { if (button.isEnabled()) button.performClick(); });
        column.addView(words);
        keys.addView(column, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        return button;
    }

    private void dress(TextView button, int fill, int ink) {
        LayerDrawable face = new LayerDrawable(new android.graphics.drawable.Drawable[]{round(fill),
                ChatHeaderIcon.drawable((ChatHeaderIcon.Icon) button.getTag(), ink)});
        face.setLayerInset(1, dp(6), dp(6), dp(6), dp(6));
        button.setBackground(new RippleDrawable(ColorStateList.valueOf(0x40ffffff & (ink | 0xff000000)), face, null));
    }

    /** A key that is on is white, as in the phone's own calls. */
    private void shown(TextView button, boolean on) {
        if (button.isActivated() == on && button.isSelected() == on) return;
        button.setActivated(on);
        button.setSelected(on);
        dress(button, on ? INK : KEY, on ? GROUND : INK);
    }

    private static GradientDrawable round(int color) {
        GradientDrawable circle = new GradientDrawable();
        circle.setShape(GradientDrawable.OVAL);
        circle.setColor(color);
        return circle;
    }

    private int dp(int value) { return Math.round(value * getResources().getDisplayMetrics().density); }

    /** A call to the other person of an encrypted chat. */
    static Intent intent(Context context, String account, String thread, String peer, String name) {
        return new Intent(context, CallActivity.class).putExtra(EXTRA_ACCOUNT, account).putExtra(EXTRA_THREAD, thread)
                .putExtra(EXTRA_PEER, peer).putExtra(EXTRA_NAME, name);
    }
}
