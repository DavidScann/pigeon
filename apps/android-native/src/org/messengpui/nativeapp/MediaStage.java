package org.messengpui.nativeapp;

import android.animation.Animator;
import android.animation.AnimatorListenerAdapter;
import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.drawable.Animatable;
import android.graphics.drawable.Drawable;
import android.os.Bundle;
import android.view.GestureDetector;
import android.view.MotionEvent;
import android.view.ScaleGestureDetector;
import android.view.VelocityTracker;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.FrameLayout;

/**
 * The touch surface of the media viewer: tap, double tap, pinch and pan of a picture, a sideways drag to the
 * neighbouring entry and a drag down to close. The rules are in {@link ViewerMath}; this only feeds them.
 */
final class MediaStage extends FrameLayout {
    interface Listener {
        void tapped();
        /** A finger came down. */
        void touched();
        /** The fingers left, or the view changed size: the picture rests where it is. */
        void settled();
        boolean has(int step);
        /** A drag began: the neighbours should show their thumbnails. */
        void dragStarted();
        void dragEnded();
        void turn(int step);
        void dismissed();
        /** How opaque the black behind the picture should be. */
        void backdrop(float alpha);
    }

    private static final int PREVIOUS = 0x7f5a0001, NEXT = 0x7f5a0002;
    private static final long SETTLE_MS = 180;

    /** What moves with the finger. */
    final FrameLayout content;
    final Picture picture;
    private final View older, newer;
    private final Listener listener;
    private final ScaleGestureDetector scaler;
    private final GestureDetector taps;
    private final float slop, fling;
    private VelocityTracker tracker;
    private ValueAnimator settling;
    private boolean zoomable, spent;
    private int axis, pointers;
    private float downX, downY, lastX, lastY;

    MediaStage(Context context, View older, View newer, Listener listener) {
        super(context);
        this.older = older;
        this.newer = newer;
        this.listener = listener;
        content = new FrameLayout(context);
        picture = new Picture(context);
        content.addView(picture, new LayoutParams(-1, -1));
        addView(content, new LayoutParams(-1, -1));
        for (View neighbour : new View[] {older, newer}) {
            neighbour.setVisibility(INVISIBLE);
            addView(neighbour, new LayoutParams(-1, -1));
        }
        slop = ViewConfiguration.get(context).getScaledTouchSlop();
        fling = 400 * context.getResources().getDisplayMetrics().density;
        scaler = new ScaleGestureDetector(context, new ScaleGestureDetector.SimpleOnScaleGestureListener() {
            @Override public boolean onScaleBegin(ScaleGestureDetector detector) { return zoomable; }

            @Override public boolean onScale(ScaleGestureDetector detector) {
                picture.zoom.pinch(detector.getScaleFactor(), detector.getFocusX(), detector.getFocusY());
                picture.invalidate();
                return true;
            }
        });
        scaler.setQuickScaleEnabled(false);
        taps = new GestureDetector(context, new GestureDetector.SimpleOnGestureListener() {
            // Only a picture has to wait to tell a tap from a double tap.
            @Override public boolean onSingleTapUp(MotionEvent event) {
                if (!zoomable) listener.tapped();
                return true;
            }

            @Override public boolean onSingleTapConfirmed(MotionEvent event) {
                if (zoomable) listener.tapped();
                return true;
            }

            @Override public boolean onDoubleTap(MotionEvent event) {
                if (!zoomable) return false;
                spent = true;
                picture.zoom.doubleTap(event.getX(), event.getY());
                picture.invalidate();
                return true;
            }
        });
        setFocusable(true);
        setClickable(true);
    }

    void zoomable(boolean value) { zoomable = value; }

    /** A sideways drag is showing the neighbours. */
    boolean dragging() { return axis == ViewerMath.SIDEWAYS; }

    @Override protected void onSizeChanged(int width, int height, int oldWidth, int oldHeight) {
        // Not during the layout pass: the picture has not taken its new size yet.
        post(listener::settled);
    }

    private boolean rtl() { return getLayoutDirection() == LAYOUT_DIRECTION_RTL; }

    @Override public boolean onInterceptTouchEvent(MotionEvent event) { return true; }

    @Override public boolean onTouchEvent(MotionEvent event) {
        if (settling != null) return true;
        scaler.onTouchEvent(event);
        int action = event.getActionMasked();
        float x = 0, y = 0;
        int count = event.getPointerCount(), counted = 0;
        for (int i = 0; i < count; i++) {
            if (action == MotionEvent.ACTION_POINTER_UP && i == event.getActionIndex()) continue;
            x += event.getX(i);
            y += event.getY(i);
            counted++;
        }
        x /= Math.max(1, counted);
        y /= Math.max(1, counted);
        if (action == MotionEvent.ACTION_DOWN) {
            listener.touched();
            spent = false;
            axis = ViewerMath.UNDECIDED;
            downX = x;
            downY = y;
            if (tracker != null) tracker.recycle();
            tracker = VelocityTracker.obtain();
        }
        if (tracker != null) tracker.addMovement(event);
        taps.onTouchEvent(event);
        switch (action) {
            case MotionEvent.ACTION_POINTER_DOWN:
                // A second finger ends the drag at once, so the pinch that follows is not held up by a slide back.
                spent = true;
                if (axis != ViewerMath.UNDECIDED) {
                    axis = ViewerMath.UNDECIDED;
                    place(0, 0);
                    listener.dragEnded();
                }
                break;
            case MotionEvent.ACTION_MOVE:
                if (picture.zoom.zoomed()) {
                    // A changed finger count moves the focus without the fingers moving.
                    if (counted == pointers) {
                        picture.zoom.pan(x - lastX, y - lastY);
                        picture.invalidate();
                    }
                    spent = true;
                } else if (!spent) {
                    drag(x - downX, y - downY);
                }
                break;
            case MotionEvent.ACTION_UP:
                if (!spent && axis != ViewerMath.UNDECIDED) released(x - downX, y - downY);
                recycle();
                listener.settled();
                break;
            case MotionEvent.ACTION_CANCEL:
                snapBack();
                recycle();
                listener.settled();
                break;
            default:
                break;
        }
        lastX = x;
        lastY = y;
        pointers = counted;
        return true;
    }

    private void recycle() {
        if (tracker != null) tracker.recycle();
        tracker = null;
    }

    private void drag(float dx, float dy) {
        if (axis == ViewerMath.UNDECIDED) {
            axis = ViewerMath.axis(dx, dy, slop);
            if (axis == ViewerMath.UNDECIDED) return;
            if (axis == ViewerMath.SIDEWAYS) listener.dragStarted();
        }
        if (axis == ViewerMath.SIDEWAYS) {
            int step = ViewerMath.side(ViewerMath.OLDER, rtl()) == (dx > 0 ? -1 : 1)
                    ? ViewerMath.OLDER : ViewerMath.NEWER;
            place(ViewerMath.resist(dx, listener.has(step)), 0);
        } else {
            place(0, Math.max(0, dy));
        }
    }

    private void place(float x, float y) {
        content.setTranslationX(x);
        content.setTranslationY(y);
        listener.backdrop(ViewerMath.backdrop(y, getHeight()));
        beside(older, ViewerMath.OLDER, x);
        beside(newer, ViewerMath.NEWER, x);
    }

    private void beside(View neighbour, int step, float x) {
        boolean shown = x != 0 && listener.has(step);
        neighbour.setVisibility(shown ? VISIBLE : INVISIBLE);
        neighbour.setTranslationX(ViewerMath.side(step, rtl()) * getWidth() + x);
    }

    private void released(float dx, float dy) {
        float vx = 0, vy = 0;
        if (tracker != null) {
            tracker.computeCurrentVelocity(1000);
            vx = tracker.getXVelocity();
            vy = tracker.getYVelocity();
        }
        if (axis == ViewerMath.SIDEWAYS) {
            int step = ViewerMath.step(dx, vx, getWidth(), slop, fling, rtl());
            if (step != ViewerMath.STAY && listener.has(step)) {
                settle(-ViewerMath.side(step, rtl()) * getWidth(), 0, () -> {
                    place(0, 0);
                    listener.dragEnded();
                    listener.turn(step);
                });
                return;
            }
        } else if (ViewerMath.dismisses(dy, vy, getHeight(), slop, fling)) {
            settle(0, getHeight(), listener::dismissed);
            return;
        }
        snapBack();
    }

    private void snapBack() {
        if (axis == ViewerMath.UNDECIDED) return;
        axis = ViewerMath.UNDECIDED;
        settle(0, 0, listener::dragEnded);
    }

    /** Slides to a resting place, at the system's animation speed, or at once when animations are off. */
    private void settle(float x, float y, Runnable end) {
        float fromX = content.getTranslationX(), fromY = content.getTranslationY();
        if (!ValueAnimator.areAnimatorsEnabled()) {
            place(x, y);
            end.run();
            return;
        }
        ValueAnimator animator = ValueAnimator.ofFloat(0, 1).setDuration(SETTLE_MS);
        animator.addUpdateListener(a -> {
            float at = (float) a.getAnimatedValue();
            place(fromX + (x - fromX) * at, fromY + (y - fromY) * at);
        });
        animator.addListener(new AnimatorListenerAdapter() {
            @Override public void onAnimationEnd(Animator animation) {
                if (settling != animation) return;
                settling = null;
                end.run();
            }
        });
        settling = animator;
        animator.start();
    }

    /** Ends any movement without acting on it, as the viewer closes or changes under the finger. */
    void stop() {
        ValueAnimator running = settling;
        settling = null;
        if (running != null) running.cancel();
        recycle();
        spent = true;
        axis = ViewerMath.UNDECIDED;
        content.setTranslationX(0);
        content.setTranslationY(0);
        older.setVisibility(INVISIBLE);
        newer.setVisibility(INVISIBLE);
        listener.backdrop(1);
    }

    @Override public boolean performClick() {
        super.performClick();
        listener.tapped();
        return true;
    }

    // A screen reader cannot swipe the picture itself.
    @Override public void onInitializeAccessibilityNodeInfo(AccessibilityNodeInfo info) {
        super.onInitializeAccessibilityNodeInfo(info);
        if (listener.has(ViewerMath.OLDER))
            info.addAction(new AccessibilityNodeInfo.AccessibilityAction(PREVIOUS, "Previous photo or video"));
        if (listener.has(ViewerMath.NEWER))
            info.addAction(new AccessibilityNodeInfo.AccessibilityAction(NEXT, "Next photo or video"));
    }

    @Override public boolean performAccessibilityAction(int action, Bundle arguments) {
        int step = action == PREVIOUS ? ViewerMath.OLDER : action == NEXT ? ViewerMath.NEWER : ViewerMath.STAY;
        if (step == ViewerMath.STAY) return super.performAccessibilityAction(action, arguments);
        if (!listener.has(step)) return false;
        listener.turn(step);
        return true;
    }

    /** One still or animated picture, placed by its zoom. */
    static final class Picture extends View {
        final ViewerMath.Zoom zoom = new ViewerMath.Zoom();
        private Drawable drawable;
        /** A sharper part of the drawable, laid over it. Owned by {@link ViewerSharpener}. */
        private Bitmap sharp;
        private Matrix sharpAt;
        private final Paint paint = new Paint(Paint.FILTER_BITMAP_FLAG);

        Picture(Context context) {
            super(context);
            setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        }

        void set(Drawable next) {
            if (drawable != null) {
                if (drawable instanceof Animatable) ((Animatable) drawable).stop();
                drawable.setCallback(null);
                unscheduleDrawable(drawable);
            }
            drawable = next;
            sharp = null;
            // The Android 8 GIF drawing works only on a software surface.
            setLayerType(next instanceof LegacyGif ? LAYER_TYPE_SOFTWARE : LAYER_TYPE_NONE, null);
            if (next != null) {
                next.setCallback(this);
                next.setBounds(0, 0, Math.max(1, next.getIntrinsicWidth()), Math.max(1, next.getIntrinsicHeight()));
            }
            zoom.reset();
            measureZoom();
            invalidate();
        }

        Drawable drawable() { return drawable; }

        void sharpen(Bitmap part, Matrix at) {
            sharp = part;
            sharpAt = at;
            invalidate();
        }

        private void measureZoom() {
            if (drawable != null)
                zoom.size(getWidth(), getHeight(), drawable.getBounds().width(), drawable.getBounds().height());
        }

        @Override protected void onSizeChanged(int width, int height, int oldWidth, int oldHeight) { measureZoom(); }

        @Override protected void onDraw(Canvas canvas) {
            if (drawable == null) return;
            canvas.save();
            canvas.translate(zoom.left(), zoom.top());
            canvas.scale(zoom.drawScale(), zoom.drawScale());
            drawable.draw(canvas);
            if (sharp != null && !sharp.isRecycled()) {
                if (sharp.hasAlpha()) {
                    // Over black, as the base is, so see-through parts are not drawn twice.
                    canvas.save();
                    canvas.concat(sharpAt);
                    paint.setColor(Color.BLACK);
                    canvas.drawRect(0, 0, sharp.getWidth(), sharp.getHeight(), paint);
                    canvas.restore();
                }
                canvas.drawBitmap(sharp, sharpAt, paint);
            }
            canvas.restore();
        }

        @Override protected boolean verifyDrawable(Drawable who) { return who == drawable || super.verifyDrawable(who); }

        @Override public void invalidateDrawable(Drawable who) {
            if (who == drawable) invalidate();
            else super.invalidateDrawable(who);
        }
    }
}
