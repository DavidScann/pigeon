package android.animation;

/** Host double: one run from the first value to the last, stepped by a test. */
public class ValueAnimator {
    public interface AnimatorUpdateListener { void onAnimationUpdate(ValueAnimator animation); }

    /** The system's "remove animations" setting. */
    public static boolean enabledForTest = true;
    /** The one started last. */
    public static ValueAnimator lastForTest;

    private final float from, to;
    private float value, fraction;
    private long delay, duration;
    private boolean running;
    private AnimatorUpdateListener listener;

    private ValueAnimator(float from, float to) {
        this.from = from;
        this.to = to;
        value = from;
    }

    public static ValueAnimator ofFloat(float... values) { return new ValueAnimator(values[0], values[1]); }
    public static boolean areAnimatorsEnabled() { return enabledForTest; }
    public void setStartDelay(long value) { delay = value; }
    public long getStartDelay() { return delay; }
    public ValueAnimator setDuration(long value) { duration = value; return this; }
    public long getDuration() { return duration; }
    public void addUpdateListener(AnimatorUpdateListener value) { listener = value; }
    public void start() {
        running = true;
        lastForTest = this;
    }
    public void cancel() { running = false; }
    public boolean isRunning() { return running; }
    public Object getAnimatedValue() { return value; }
    public float getAnimatedFraction() { return fraction; }
    public void setInterpolator(TimeInterpolator value) {}
    public void advanceForTest(float fraction) {
        if (!running) return;
        this.fraction = fraction;
        value = from + (to - from) * fraction;
        if (listener != null) listener.onAnimationUpdate(this);
    }
}
