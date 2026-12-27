package org.messengpui.nativeapp;

import android.Manifest;
import android.app.Activity;
import android.annotation.SuppressLint;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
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
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

/**
 * A voice call with one person, made here or ringing. This app draws the screen; Meta's own call page, signed in with this
 * session, carries the call behind it (see {@link CallPage}). Leaving the screen keeps the call, under
 * {@link CallService}.
 *
 * <p>It runs in a process of its own, which is gone when the call is over, with browser data of its own, of
 * which {@link CallProfile} says what stays.
 */
public final class CallActivity extends Activity {
    static final String EXTRA_ACCOUNT = "account", EXTRA_PEER = "peer", EXTRA_THREAD = "thread", EXTRA_NAME = "name";
    /** Of a call from the other person: which one it is, until when it rings, and whether it is answered. */
    static final String EXTRA_TOKEN = "token", EXTRA_UNTIL = "until", EXTRA_ANSWER = "answer";
    private static final String ACTION_RING_OVER = "org.messengpui.nativeapp.RING_OVER";
    private static final int ASK_MICROPHONE = 1;
    private static final long FAREWELL_MS = 1_200;
    private static final int GROUND = 0xff16181c, INK = 0xffffffff, QUIET = 0xffb8bcc4, KEY = 0xff34383f, RED = 0xffe53935, GREEN = 0xff2e9e4f;

    /** The call under way in this process, for {@link CallService}. */
    static CallActivity current;

    private final Handler main = new Handler(Looper.getMainLooper());
    private CallAudio audio;
    private PowerManager.WakeLock nearEar;
    private CallBrowser browser;
    private FrameLayout root;
    private TextView status, mute, speaker;
    private LinearLayout keys;
    private String token;
    private boolean incoming, ringing, muted, loud, closing, left;
    /** The other person's picture, or null. */
    Bitmap picture;
    private final BroadcastReceiver ringOver = new BroadcastReceiver() {
        @Override public void onReceive(Context context, Intent intent) {
            if (closing || !token.equals(intent.getStringExtra(EXTRA_TOKEN)) || !ringing && !intent.getBooleanExtra(EXTRA_ANSWER, false)) return;
            hangUp();
        }
    };
    private long talkingSince;

    @SuppressLint("UnspecifiedRegisterReceiverFlag") // Older versions have no such flag; the sender names this app.
    @SuppressWarnings("deprecation")
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        String peer = getIntent().getStringExtra(EXTRA_PEER);
        // One that Android closed for want of memory is over. It never calls again by itself.
        if (state != null || current != null || CallHandoff.links(peer).isEmpty()) { finish(); return; }
        current = this;
        token = String.valueOf(getIntent().getStringExtra(EXTRA_TOKEN));
        incoming = getIntent().hasExtra(EXTRA_TOKEN);
        // A call is answered and ended without unlocking the phone.
        if (Build.VERSION.SDK_INT >= 27) { setShowWhenLocked(true); setTurnScreenOn(incoming); }
        else getWindow().addFlags(WindowManager.LayoutParams.FLAG_SHOW_WHEN_LOCKED | (!incoming ? 0 : WindowManager.LayoutParams.FLAG_TURN_SCREEN_ON));
        setVolumeControlStream(android.media.AudioManager.STREAM_VOICE_CALL);
        getWindow().setStatusBarColor(GROUND);
        getWindow().setNavigationBarColor(GROUND);
        getWindow().getDecorView().setSystemUiVisibility(0);
        draw();
        if (!incoming) { inCall(); return; }
        IntentFilter filter = new IntentFilter(ACTION_RING_OVER);
        if (Build.VERSION.SDK_INT >= 33) registerReceiver(ringOver, filter, RECEIVER_NOT_EXPORTED); else registerReceiver(ringOver, filter);
        // It takes a while to open, so it does while this still rings.
        if (!browse()) return;
        if (getIntent().getBooleanExtra(EXTRA_ANSWER, false)) { answer(); return; }
        long rings = getIntent().getLongExtra(EXTRA_UNTIL, 0) - System.currentTimeMillis();
        if (rings <= 0) { finish(); return; }
        ringing = true;
        status.setText("Audio call");
        key(keys, ChatHeaderIcon.Icon.HANG_UP, "Decline", RED, view -> decline());
        key(keys, ChatHeaderIcon.Icon.PHONE, "Answer", GREEN, view -> answer());
        main.postDelayed(() -> { if (ringing) over("Call ended"); }, rings);
    }

    /** Answered from the notification while this screen rings. One call at a time. */
    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        if (ringing && intent.getBooleanExtra(EXTRA_ANSWER, false) && token.equals(intent.getStringExtra(EXTRA_TOKEN))) answer();
    }

    private void answer() {
        ringing = false;
        tell(MessengerSyncService.ACTION_JOINED_CALL);
        inCall();
    }

    /** {@link CallRingingService} tells the other person, for which the browser is left to it. */
    private void decline() {
        tell(MessengerSyncService.ACTION_DISMISS_CALL);
        leave();
    }

    /** Goes from a call that still rings: it can be answered from the notification, and is not declined. */
    private void leave() {
        ringing = false;
        closing = left = true;
        browser.leave();
        // Later than that service ever closes it, in case it never ran.
        new Handler(Looper.getMainLooper()).postDelayed(() -> { if (current == null) CallBrowser.closeOnly(CallActivity::gone); }, 90_000);
        finish();
    }

    /** The ringing is the main process's, which also keeps account of missed calls. */
    private void tell(String action) {
        try {
            startService(new Intent(this, MessengerSyncService.class).setAction(action).putExtra(CallOpenActivity.EXTRA_TOKEN, token));
        } catch (RuntimeException notRunning) { /* Then nothing rings either. */ }
    }

    /** The other person gave up, or it was ignored: a screen that rings for that call goes. */
    static void ringOver(Context context, String token) {
        context.sendBroadcast(new Intent(ACTION_RING_OVER).setPackage(context.getPackageName()).putExtra(EXTRA_TOKEN, token));
    }

    /** The answered call is over, also where the page would stay in it alone. */
    static void callOver(Context context, String token) {
        context.sendBroadcast(new Intent(ACTION_RING_OVER).setPackage(context.getPackageName()).putExtra(EXTRA_TOKEN, token).putExtra(EXTRA_ANSWER, true));
    }

    private void inCall() {
        status.setText("Connecting…");
        keys.removeAllViews();
        speaker = key(keys, ChatHeaderIcon.Icon.SPEAKER, "Speaker", KEY, view -> loud(!loud));
        mute = key(keys, ChatHeaderIcon.Icon.MIC_OFF, "Mute", KEY, view -> {
            if (browser != null) browser.tap(muted ? CallPage.Tap.UNMUTE : CallPage.Tap.MUTE);
            shown(mute, muted = !muted);
        });
        key(keys, ChatHeaderIcon.Icon.HANG_UP, "End call", RED, view -> hangUp());
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) begin();
        else requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, ASK_MICROPHONE);
    }

    @Override public void onRequestPermissionsResult(int request, String[] names, int[] results) {
        if (request != ASK_MICROPHONE || closing || audio != null) return;
        if (results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED) begin();
        else over("Allow the microphone to call");
    }

    private void begin() {
        if (!CallService.start(this, name())) { over("Couldn’t start the call"); return; }
        audio = new CallAudio(this);
        audio.begin();
        PowerManager power = getSystemService(PowerManager.class);
        if (power.isWakeLockLevelSupported(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK)) {
            nearEar = power.newWakeLock(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK, "pigeon:call");
            nearEar.setReferenceCounted(false);
        }
        loud(false);
        if (browser == null && !browse()) return;
        browser.answer();
    }

    /** Gets the browser that the call goes through. It may have been opened when the call began to ring. */
    private boolean browse() {
        browser = CallBrowser.open(this, String.valueOf(getIntent().getStringExtra(EXTRA_ACCOUNT)), getIntent().getStringExtra(EXTRA_PEER), incoming);
        if (browser == null) { over("Couldn’t start the call"); return false; }
        browser.show(root, new CallBrowser.Listener() {
            @Override public void read(CallPage.Reading now) { if (!closing) seen(now); }
            @Override public void over(String why) { CallActivity.this.over(why); }
        });
        return !closing;
    }

    private void seen(CallPage.Reading now) {
        if (now.phase == CallPage.Phase.ENDED) { over(now.reason == null ? "Call ended" : now.reason); return; }
        if (now.phase == CallPage.Phase.TALKING && talkingSince == 0) {
            talkingSince = SystemClock.elapsedRealtime();
            CallService.talking(this, name(), System.currentTimeMillis());
        }
        // The page has the last word on what is heard, whatever was tapped.
        if (now.phase != CallPage.Phase.OPENING) shown(mute, muted = now.muted);
        status.setText(now.phase == CallPage.Phase.TALKING ? CallPage.length(SystemClock.elapsedRealtime() - talkingSince)
                : now.phase == CallPage.Phase.OPENING || incoming ? "Connecting…" : "Calling…");
    }

    /** Ends the call from here: the page tells the other person, then goes. */
    void hangUp() {
        if (closing) return;
        over("Call ended");
    }

    private void over(String why) {
        if (closing) return;
        closing = true;
        ringing = false;
        if (browser != null) browser.stop();
        status.setText(why);
        status.announceForAccessibility(why);
        for (int i = 0; i < keys.getChildCount(); i++) ((ViewGroup) keys.getChildAt(i)).getChildAt(0).setEnabled(false);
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

    @Override public void onBackPressed() {
        if (ringing) leave(); else if (closing || browser == null) super.onBackPressed(); else moveTaskToBack(true);
    }

    @Override protected void onDestroy() {
        super.onDestroy();
        if (current != this) return;
        closing = true;
        main.removeCallbacksAndMessages(null);
        try { unregisterReceiver(ringOver); } catch (IllegalArgumentException never) { /* It did not ring here. */ }
        if (nearEar != null && nearEar.isHeld()) nearEar.release();
        if (audio != null) audio.end();
        CallService.stop(this);
        // Without one the browser's data was not touched, and is not this process's to touch.
        if (left) { current = null; return; }
        if (browser == null) gone(); else browser.close(CallActivity::gone);
    }

    static void gone() {
        current = null;
        android.os.Process.killProcess(android.os.Process.myPid());
    }

    // ---- the screen ---------------------------------------------------------------------------

    /** With app lock on, a ring comes without the caller's name: who it is stays hidden. */
    private boolean named() {
        String name = getIntent().getStringExtra(EXTRA_NAME);
        return name != null && !name.trim().isEmpty();
    }

    private String name() {
        return !named() ? incoming ? "Incoming call" : "Pigeon call" : getIntent().getStringExtra(EXTRA_NAME).trim();
    }

    private void draw() {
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
        AvatarDisk.Entry saved = incoming && !named() ? null : new AvatarDisk(getCacheDir(), String.valueOf(getIntent().getStringExtra(EXTRA_ACCOUNT)))
                .last(String.valueOf(getIntent().getStringExtra(EXTRA_THREAD)));
        picture = saved == null ? null : BitmapFactory.decodeByteArray(saved.jpeg, 0, saved.jpeg.length);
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
        keys = new LinearLayout(this);
        keys.setGravity(Gravity.CENTER);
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

    /** A call from the other person of an encrypted chat. {@code name} is null where it may not be shown. */
    static Intent incoming(Context context, String account, String thread, String peer, String name, String token, long until) {
        return intent(context, account, name == null ? null : thread, peer, name).putExtra(EXTRA_TOKEN, token)
                .putExtra(EXTRA_UNTIL, until).setData(android.net.Uri.fromParts("messengpui", "ringing/" + token, null))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
    }

    /** A call to the other person of an encrypted chat. */
    static Intent intent(Context context, String account, String thread, String peer, String name) {
        return new Intent(context, CallActivity.class).putExtra(EXTRA_ACCOUNT, account).putExtra(EXTRA_THREAD, thread)
                .putExtra(EXTRA_PEER, peer).putExtra(EXTRA_NAME, name);
    }
}
