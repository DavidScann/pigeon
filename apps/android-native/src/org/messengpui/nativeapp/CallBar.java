package org.messengpui.nativeapp;

import android.animation.Animator;
import android.animation.AnimatorListenerAdapter;
import android.animation.ValueAnimator;
import android.annotation.SuppressLint;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.graphics.Color;
import android.graphics.Insets;
import android.graphics.Typeface;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowInsets;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;

/**
 * The green bar over the app's screens while a call rings or goes on: who it is with, how long it lasts, and
 * a tap to it. It moves the screen under it down and covers nothing.
 *
 * <p>The call is in another process, so {@link CallActivity} says what it does by broadcast, and is asked
 * when a screen comes up. A ring is known here. All of this is on the main thread, but {@link #ring}.
 */
final class CallBar extends FrameLayout {
    static final String ACTION_ASK = "org.messengpui.nativeapp.CALL_ASK";
    private static final String ACTION_STATE = "org.messengpui.nativeapp.CALL_STATE";
    private static final String EXTRA_NAME = "name", EXTRA_SINCE = "since", EXTRA_ON = "on", EXTRA_GROUP = "group";
    /** Dark enough for white letters. */
    private static final int GREEN = 0xff1f7a3a;
    private static final int HIGH = 48;
    /** As Material's and Apple's guidelines ask: it comes gently, leaves faster, and what moves can turn back midway. */
    private static final long ENTER_MS = 300, LEAVE_MS = 200, WORDS_MS = 150;
    /** A call that does not answer for this long is gone with its process. */
    private static final long SILENCE_MS = 5_000;

    /** What rings: its screen, the caller where the name may be shown, and until when. */
    private static final class Ring {
        final Intent open; final String name; final boolean video; final long until;
        Ring(Intent open, String name, boolean video, long until) { this.open = open; this.name = name; this.video = video; this.until = until; }
    }

    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final List<CallBar> SHOWN = new ArrayList<>();
    private static Ring ring;
    private static boolean on, group, listening;
    private static String with;
    private static long since, heard;
    private static final Runnable TICK = CallBar::tick;

    private final LinearLayout strip;
    private final TextView name, detail;
    /** The screen that has to make room by itself, or null. */
    private View below;
    /** How far it is out from under the status bar, from 0 to 1, and where that goes. */
    private float out;
    private boolean shows;
    private int top;
    private ValueAnimator slide;

    // ---- what is known ------------------------------------------------------------------------

    /** From any thread: this call rings, and is answered on the screen that {@code open} brings up. */
    static void ring(Intent open, String name, boolean video, long until) {
        MAIN.post(() -> { ring = new Ring(open, name, video, until); refresh(); });
    }

    /** Whether a call rings or goes on, as far as this process knows. */
    static boolean busy() { return on || ring != null && ring.until > System.currentTimeMillis(); }

    static void quiet() { MAIN.post(() -> { ring = null; refresh(); }); }

    /** From the call's process. {@code since} is when they began to talk, or 0. A {@code group}'s call rings nobody. */
    static void tell(Context context, boolean on, String name, long since, boolean group) {
        context.sendBroadcast(new Intent(ACTION_STATE).setPackage(context.getPackageName())
                .putExtra(EXTRA_ON, on).putExtra(EXTRA_NAME, name).putExtra(EXTRA_SINCE, since).putExtra(EXTRA_GROUP, group));
    }

    @SuppressLint("UnspecifiedRegisterReceiverFlag") // Older versions have no such flag; the sender names this app.
    private static void listen(Context app) {
        if (listening) return;
        listening = true;
        BroadcastReceiver told = new BroadcastReceiver() {
            @Override public void onReceive(Context context, Intent intent) {
                on = intent.getBooleanExtra(EXTRA_ON, false);
                with = intent.getStringExtra(EXTRA_NAME);
                since = intent.getLongExtra(EXTRA_SINCE, 0);
                group = intent.getBooleanExtra(EXTRA_GROUP, false);
                heard = SystemClock.elapsedRealtime();
                refresh();
            }
        };
        IntentFilter filter = new IntentFilter(ACTION_STATE);
        if (Build.VERSION.SDK_INT >= 33) app.registerReceiver(told, filter, Context.RECEIVER_NOT_EXPORTED); else app.registerReceiver(told, filter);
    }

    private static void ask(Context context) { context.sendBroadcast(new Intent(ACTION_ASK).setPackage(context.getPackageName())); }

    private static void tick() {
        if (SHOWN.isEmpty()) return;
        if (on) {
            if (SystemClock.elapsedRealtime() - heard > SILENCE_MS) on = false; else ask(SHOWN.get(0).getContext());
        }
        refresh();
    }

    private static void refresh() {
        MAIN.removeCallbacks(TICK);
        if (ring != null && ring.until <= System.currentTimeMillis()) ring = null;
        for (CallBar bar : SHOWN) bar.draw();
        if (!SHOWN.isEmpty() && (on || ring != null)) MAIN.postDelayed(TICK, 1_000);
    }

    // ---- the bar ------------------------------------------------------------------------------

    /** Puts the bar over what this window shows, now and later. Once for a window. */
    static void over(Window window) {
        View content = window == null ? null : window.findViewById(android.R.id.content);
        if (content == null || !(content.getParent() instanceof ViewGroup)) return;
        ViewGroup frame = (ViewGroup) content.getParent();
        for (int i = 0; i < frame.getChildCount(); i++) if (frame.getChildAt(i) instanceof CallBar) return;
        CallBar bar = new CallBar(window.getContext());
        // Android has frames of both kinds: one puts the screen below the bar, the other needs to be told.
        if (frame instanceof LinearLayout) {
            frame.addView(bar, frame.indexOfChild(content), new LinearLayout.LayoutParams(-1, -2));
            content.setLayoutParams(new LinearLayout.LayoutParams(-1, 0, 1));
        } else if (frame instanceof FrameLayout) {
            frame.addView(bar, new FrameLayout.LayoutParams(-1, -2, Gravity.TOP));
            bar.below = content;
        } else return;
        frame.setOnApplyWindowInsetsListener((view, insets) -> {
            boolean shown = bar.getVisibility() == VISIBLE;
            // Without the bar this frame keeps clear of the phone's bars itself. With it, the bar and the screen do.
            if (shown) view.setPadding(0, 0, 0, 0);
            else bar.push(0);
            return shown ? bar.under(insets) : view.onApplyWindowInsets(insets);
        });
    }

    private void push(int down) {
        if (below == null) return;
        MarginLayoutParams place = (MarginLayoutParams) below.getLayoutParams();
        if (place.topMargin == down) return;
        place.topMargin = down;
        below.setLayoutParams(place);
    }

    private CallBar(Context context) {
        super(context);
        setVisibility(GONE);
        strip = new LinearLayout(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        strip.setGravity(Gravity.CENTER_VERTICAL);
        strip.setPadding(ScreenParts.dp(context, 16), 0, ScreenParts.dp(context, 16), 0);
        strip.setBackground(new android.graphics.drawable.RippleDrawable(android.content.res.ColorStateList.valueOf(0x33ffffff),
                new android.graphics.drawable.ColorDrawable(GREEN), null));
        ImageView icon = new ImageView(context);
        icon.setImageResource(android.R.drawable.stat_sys_phone_call);
        icon.setColorFilter(Color.WHITE);
        icon.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        strip.addView(icon, new LinearLayout.LayoutParams(ScreenParts.dp(context, 20), ScreenParts.dp(context, 20)));
        name = words(context, Typeface.BOLD);
        name.setEllipsize(TextUtils.TruncateAt.END);
        LinearLayout.LayoutParams wide = new LinearLayout.LayoutParams(0, -2, 1);
        wide.setMarginStart(ScreenParts.dp(context, 12));
        wide.setMarginEnd(ScreenParts.dp(context, 12));
        strip.addView(name, wide);
        detail = words(context, Typeface.NORMAL);
        detail.setFontFeatureSettings("tnum");
        strip.addView(detail);
        strip.setOnClickListener(view -> open());
        addView(strip, new LayoutParams(-1, ScreenParts.dp(context, HIGH), Gravity.BOTTOM));
    }

    private static TextView words(Context context, int style) {
        TextView words = new TextView(context);
        words.setTextColor(Color.WHITE);
        words.setTextSize(15);
        words.setSingleLine(true);
        words.setTypeface(Typeface.create("sans-serif", style));
        return words;
    }

    @Override protected void onAttachedToWindow() {
        super.onAttachedToWindow();
        listen(getContext().getApplicationContext());
        SHOWN.add(this);
        ask(getContext());
        refresh();
        post(() -> seen = true);
    }

    @Override protected void onDetachedFromWindow() {
        super.onDetachedFromWindow();
        SHOWN.remove(this);
        if (slide != null) slide.cancel();
        slide = null;
    }

    /** Back from the call's own screen, or from another app. */
    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused) { ask(getContext()); refresh(); }
    }

    /** Below the phone's status bar, which the screen need not leave room for then. */
    private WindowInsets under(WindowInsets insets) {
        top = insets.getSystemWindowInsetTop();
        int left = insets.getSystemWindowInsetLeft(), right = insets.getSystemWindowInsetRight();
        setPadding(0, top, 0, 0);
        slid(out);
        int edge = ScreenParts.dp(getContext(), 16);
        strip.setPadding(edge + left, 0, edge + right, 0);
        if (Build.VERSION.SDK_INT < 30) return insets.replaceSystemWindowInsets(left, 0, right, insets.getSystemWindowInsetBottom());
        WindowInsets.Builder rest = new WindowInsets.Builder(insets);
        for (int type : new int[]{WindowInsets.Type.statusBars(), WindowInsets.Type.displayCutout(), WindowInsets.Type.navigationBars(), WindowInsets.Type.captionBar()}) {
            Insets now = insets.getInsets(type);
            rest.setInsets(type, Insets.of(now.left, 0, now.right, now.bottom));
        }
        return rest.build();
    }

    /** Its height grows from nothing, so that it comes out from under the status bar and moves the screen along. */
    private void slid(float now) {
        out = now;
        int high = top + Math.round(ScreenParts.dp(getContext(), HIGH) * now);
        ViewGroup.LayoutParams size = getLayoutParams();
        if (size.height != high) { size.height = high; setLayoutParams(size); }
        push(high);
    }

    private void draw() {
        boolean wanted = on || ring != null;
        if (wanted) {
            // With app lock on, nobody learns here who it is.
            String who = LockGate.on(getContext()) ? null : on ? with : ring.name;
            String kind = on ? "Ongoing call" : ring.video ? "Incoming video call" : "Incoming audio call";
            boolean named = who != null && !who.trim().isEmpty();
            String says = !on ? named ? kind : "Tap to answer" : since == 0 ? group ? "Connecting…" : "Calling…" : CallPage.length(System.currentTimeMillis() - since);
            // Only words of another kind fade in: the time counts on in place.
            boolean turned = shows && !kind.contentEquals(kindShown);
            kindShown = kind;
            set(name, named ? who.trim() : kind);
            set(detail, says);
            strip.setContentDescription((named ? who.trim() + ", " : "") + kind + ". Open call");
            if (turned && moves()) for (TextView words : new TextView[]{name, detail}) {
                words.setAlpha(0);
                words.animate().alpha(1).setDuration(WORDS_MS);
            }
        }
        if (wanted == shows) return;
        shows = wanted;
        strip.setClickable(wanted);
        if (slide != null) slide.cancel();
        if (wanted && getVisibility() != VISIBLE) { out = 0; setVisibility(VISIBLE); requestApplyInsets(); }
        // A screen that opens during a call has the bar from the start.
        if (!moves() || !isLaidOut() && !seen) { settle(); return; }
        slide = ValueAnimator.ofFloat(out, wanted ? 1 : 0);
        slide.setDuration(Math.max(1, Math.round((wanted ? ENTER_MS : LEAVE_MS) * Math.abs((wanted ? 1 : 0) - out))));
        slide.setInterpolator(wanted ? PageMotion.ENTER : PageMotion.LEAVE);
        slide.addUpdateListener(at -> slid((Float) at.getAnimatedValue()));
        slide.addListener(new AnimatorListenerAdapter() {
            private boolean cancelled;
            @Override public void onAnimationCancel(Animator animation) { cancelled = true; }
            @Override public void onAnimationEnd(Animator animation) { if (!cancelled) settle(); }
        });
        slide.start();
    }

    private String kindShown = "";
    /** The window was drawn before, without the bar. */
    private boolean seen;

    /** Whether things move at all: Android can be told to remove animations. */
    private static boolean moves() { return ValueAnimator.areAnimatorsEnabled(); }

    private void settle() {
        slide = null;
        slid(shows ? 1 : 0);
        if (shows) return;
        setVisibility(GONE);
        requestApplyInsets();
    }

    private static void set(TextView view, String text) { if (!TextUtils.equals(view.getText(), text)) view.setText(text); }

    private void open() {
        // The call screen has a task of its own, which this brings to the front.
        Intent call = on || ring == null ? new Intent(getContext(), CallActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK) : ring.open;
        try { getContext().startActivity(call); } catch (RuntimeException unavailable) { /* It ended just now. */ }
    }
}
