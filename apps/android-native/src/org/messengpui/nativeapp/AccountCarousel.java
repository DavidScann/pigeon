package org.messengpui.nativeapp;

import android.animation.Animator;
import android.animation.AnimatorListenerAdapter;
import android.animation.ValueAnimator;
import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Typeface;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.VelocityTracker;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.ViewGroup;
import android.view.animation.PathInterpolator;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;

/**
 * The accounts of this phone as pictures side by side at the top of the Menu page, the open one large in the middle.
 * Another one is opened by turning to it, with a swipe or a tap on its picture. The last place adds an account.
 */
@SuppressLint("ViewConstructor")
final class AccountCarousel extends LinearLayout {
    interface Host {
        List<Accounts.Account> all();
        /** Paints the picture of this account over the initial, when there is one. */
        void picture(TextView view, String account);
        /** Why no other account can be opened now, or null. */
        String refusal();
        /** Opens another account. This page is replaced by its own once it is there. */
        void turn(String account, java.util.function.Consumer<String> refused);
        void add();
        /** Whether the open account was just turned to and has no connection yet. */
        boolean connecting();
    }

    static final String IN_CALL = "End the call to switch";
    private static final String ADD = "Add account", CONNECTING = "Connecting…", TAP = "Tap to log in";
    private static final int SIZE = 96, ROOM = 112;
    /** Long enough to swipe on over an account without opening it. */
    private static final long STAY_MS = 500;
    private static final long REST_MS = 250, DIM_MS = 150, SAY_MS = 2_200, LOOK_MS = 250;
    private static final float DIM = 0.38f;

    private final Palette palette;
    private final Host host;
    private final String open;
    private final List<Accounts.Account> all;
    private final List<TextView> pictures = new ArrayList<>();
    private final Stage stage;
    private final TextView name, status;
    private final Ring ring;
    private final float density;
    private float at;
    /** The open one's place, and whether another one is on its way to be opened. */
    private int home;
    private boolean turning, dimmed;
    private ValueAnimator going;
    private final Runnable stay = this::turn, looks = this::look, quiet = () -> { say(""); place(); };

    /** {@code own} is the open account's name as it is known now. */
    AccountCarousel(Context context, Palette palette, Host host, String open, String own) {
        super(context);
        this.palette = palette;
        this.host = host;
        this.open = open;
        density = context.getResources().getDisplayMetrics().density;
        setOrientation(VERTICAL);
        all = new ArrayList<>();
        for (Accounts.Account one : host.all()) {
            if (one.id.equals(open)) home = all.size();
            all.add(one.id.equals(open) ? new Accounts.Account(one.slot, open, own) : one);
        }
        if (all.isEmpty()) all.add(new Accounts.Account(0, open, own));
        stage = new Stage(context);
        LayoutParams wide = new LayoutParams(-1, dp(ROOM));
        wide.topMargin = dp(8);
        addView(stage, wide);
        for (int i = 0; i <= all.size(); i++) stage.addView(picture(i), new FrameLayout.LayoutParams(dp(SIZE), dp(SIZE), Gravity.CENTER));
        ring = new Ring(context);
        stage.addView(ring, new FrameLayout.LayoutParams(dp(ROOM), dp(ROOM), Gravity.CENTER));
        name = ScreenParts.text(context, "", 22, palette.ink);
        name.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        ScreenParts.inCenter(name);
        name.setPadding(dp(16), dp(8), dp(16), 0);
        ScreenParts.heading(name);
        addView(name, new LayoutParams(-1, -2));
        status = ScreenParts.text(context, "", 14, palette.muted);
        ScreenParts.inCenter(status);
        status.setPadding(dp(16), 0, dp(16), dp(8));
        status.setAccessibilityLiveRegion(ACCESSIBILITY_LIVE_REGION_POLITE);
        addView(status, new LayoutParams(-1, -2));
        at = home;
        place();
        if (host.connecting()) { say(CONNECTING); ring.turn(true); postDelayed(looks, LOOK_MS); }
    }

    private int dp(float size) { return Math.round(size * density); }

    private TextView picture(int place) {
        boolean add = place == all.size();
        Accounts.Account one = add ? null : all.get(place);
        TextView view = ScreenParts.round(getContext(), add ? "+" : NativeInboxAdapter.initial(one.name),
                add ? palette.surface : NativeInboxAdapter.avatarColor(one.id));
        if (add) view.setTextColor(palette.ink);
        else host.picture(view, one.id);
        view.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_YES);
        view.setContentDescription(add ? ADD : one.name.isEmpty() ? "Account " + (place + 1) : one.name);
        view.setSelected(place == home);
        view.setFocusable(true);
        view.setAccessibilityDelegate(new AccessibilityDelegate() {
            @Override public void onInitializeAccessibilityNodeInfo(View seen, android.view.accessibility.AccessibilityNodeInfo info) {
                super.onInitializeAccessibilityNodeInfo(seen, info);
                info.setClassName("android.widget.Button");
            }
        });
        view.setOnClickListener(pressed -> press(place));
        pictures.add(view);
        return view;
    }

    private void press(int place) {
        if (turning) return;
        if (place == all.size() && Math.round(at) == place) {
            if (refused()) return;
            host.add();
            return;
        }
        if (place != Math.round(at)) settle(place);
    }

    /** Says why and turns back when no other account can be opened. */
    private boolean refused() {
        String why = host.refusal();
        if (why == null) return false;
        go(home);
        say(why);
        postDelayed(quiet, SAY_MS);
        return true;
    }

    private void settle(int to) {
        halt();
        if (to != home && refused()) return;
        go(to);
        say(to == all.size() ? TAP : "");
        dim(to == all.size());
        if (to != home && to < all.size()) postDelayed(stay, REST_MS + STAY_MS);
    }

    private void turn() {
        int to = Math.round(at);
        if (turning || to == home || to >= all.size() || refused()) return;
        turning = true;
        ring.turn(true);
        say(CONNECTING);
        dim(true);
        host.turn(all.get(to).id, this::back);
    }

    /** The other account could not be opened: everything is as it was. */
    private void back(String why) {
        turning = false;
        ring.turn(false);
        dim(false);
        go(home);
        say(why);
        if (!why.isEmpty()) postDelayed(quiet, SAY_MS);
    }

    /** Looks whether the open account is connected by now. */
    private void look() {
        if (turning || !ring.turns) return;
        if (host.connecting()) { postDelayed(looks, LOOK_MS); return; }
        ring.turn(false);
        if (CONNECTING.contentEquals(status.getText())) say("");
    }

    private void halt() {
        removeCallbacks(stay);
        removeCallbacks(quiet);
        if (going != null) going.cancel();
        going = null;
    }

    private void go(int to) {
        halt();
        if (!ValueAnimator.areAnimatorsEnabled() || at == to) { at = to; place(); return; }
        going = ValueAnimator.ofFloat(at, to);
        going.setDuration(REST_MS);
        going.setInterpolator(new PathInterpolator(0.2f, 0, 0, 1));
        going.addUpdateListener(now -> { at = (float) now.getAnimatedValue(); place(); });
        going.addListener(new AnimatorListenerAdapter() {
            @Override public void onAnimationEnd(Animator ended) { if (going == ended) going = null; }
        });
        going.start();
    }

    private void place() {
        boolean held = host.refusal() != null;
        int way = getLayoutDirection() == LAYOUT_DIRECTION_RTL ? -1 : 1;
        for (int i = 0; i < pictures.size(); i++) {
            float away = i - at, scale = CarouselMath.scale(away), alpha = CarouselMath.alpha(away, held);
            View picture = pictures.get(i);
            picture.setTranslationX(away * CarouselMath.GAP * density * way);
            picture.setScaleX(scale);
            picture.setScaleY(scale);
            picture.setAlpha(alpha);
            // One that cannot be seen cannot be pressed. TalkBack still finds the neighbours.
            picture.setVisibility(alpha == 0 ? INVISIBLE : VISIBLE);
        }
        int near = Math.max(0, Math.min(all.size(), Math.round(at)));
        String words = near == all.size() ? ADD : all.get(near).name;
        if (!words.contentEquals(name.getText())) name.setText(words);
        name.setAlpha(CarouselMath.nameAlpha(at));
    }

    private void say(String words) { if (!words.contentEquals(status.getText())) status.setText(words); }

    /** The rows below belong to the account that is open, not to the one in the middle. */
    private void dim(boolean on) {
        if (dimmed == on || !(getParent() instanceof ViewGroup)) return;
        dimmed = on;
        ViewGroup page = (ViewGroup) getParent();
        for (int i = page.indexOfChild(this) + 1; i < page.getChildCount(); i++) {
            View row = page.getChildAt(i);
            row.animate().cancel();
            if (ValueAnimator.areAnimatorsEnabled()) row.animate().alpha(on ? DIM : 1).setDuration(DIM_MS).start();
            else row.setAlpha(on ? DIM : 1);
        }
    }

    @Override protected void onDetachedFromWindow() {
        halt();
        removeCallbacks(looks);
        super.onDetachedFromWindow();
    }

    /** Takes the swipes. A finger that goes up or down first scrolls the page as ever. */
    private final class Stage extends FrameLayout {
        private final int slop = ViewConfiguration.get(getContext()).getScaledTouchSlop();
        private VelocityTracker speed;
        private float downX, downY, from;
        private boolean dragging;

        Stage(Context context) {
            super(context);
            setClipChildren(false);
        }

        @Override public boolean onInterceptTouchEvent(MotionEvent event) {
            follow(event);
            return dragging;
        }

        @SuppressLint("ClickableViewAccessibility") // Presses are the pictures' own clicks.
        @Override public boolean onTouchEvent(MotionEvent event) {
            follow(event);
            return true;
        }

        private void follow(MotionEvent event) {
            int action = event.getActionMasked();
            if (action == MotionEvent.ACTION_DOWN) {
                if (turning) return;
                halt();
                downX = event.getX();
                downY = event.getY();
                from = at;
                dragging = false;
                if (speed != null) speed.recycle();
                speed = VelocityTracker.obtain();
            }
            if (speed == null) return;
            speed.addMovement(event);
            float moved = event.getX() - downX;
            if (action == MotionEvent.ACTION_MOVE) {
                if (!dragging && Math.abs(moved) > slop && Math.abs(moved) > Math.abs(event.getY() - downY)) {
                    dragging = true;
                    downX = event.getX();
                    moved = 0;
                    getParent().requestDisallowInterceptTouchEvent(true);
                    say("");
                }
                if (!dragging) return;
                at = CarouselMath.dragged(from, moved * way() / (CarouselMath.GAP * density), all.size(), host.refusal() != null);
                place();
            } else if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
                speed.computeCurrentVelocity(1000);
                float velocity = action == MotionEvent.ACTION_CANCEL ? 0 : speed.getXVelocity() * way() / density;
                speed.recycle();
                speed = null;
                boolean was = dragging;
                dragging = false;
                if (was) settle(CarouselMath.rest(from, at, velocity, all.size(), host.refusal() != null));
                // It was touched while it still moved.
                else if (at != Math.round(at)) settle(Math.round(at));
                else if (Math.round(at) != home && Math.round(at) < all.size()) settle(Math.round(at));
            }
        }

        /** To the left is on to the next, or to the right where one reads that way. */
        private int way() { return AccountCarousel.this.getLayoutDirection() == LAYOUT_DIRECTION_RTL ? 1 : -1; }
    }

    /** Turns around the picture in the middle while its account connects. */
    private static final class Ring extends View {
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        boolean turns;

        Ring(Context context) {
            super(context);
            setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeCap(Paint.Cap.ROUND);
            paint.setStrokeWidth(3 * context.getResources().getDisplayMetrics().density);
            paint.setColor(0xff0a7cff);
        }

        void turn(boolean on) { turns = on; invalidate(); }

        @Override protected void onDraw(Canvas canvas) {
            if (!turns) return;
            float in = paint.getStrokeWidth();
            boolean moves = ValueAnimator.areAnimatorsEnabled();
            canvas.drawArc(in, in, getWidth() - in, getHeight() - in, moves ? android.os.SystemClock.uptimeMillis() % 1000 * .36f - 90 : -90, 90, false, paint);
            if (moves) postInvalidateOnAnimation();
        }
    }
}
