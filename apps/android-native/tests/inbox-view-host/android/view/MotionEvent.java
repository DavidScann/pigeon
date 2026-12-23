package android.view;

public final class MotionEvent {
    public static final int ACTION_DOWN = 0, ACTION_UP = 1, ACTION_MOVE = 2, ACTION_CANCEL = 3, ACTION_POINTER_DOWN = 5;
    private int action;
    private float x,y;
    private long elapsed;
    private int pointers = 1;
    public MotionEvent(int action, float x, float y, long elapsed, int pointers) {
        this.action=action; this.x=x; this.y=y; this.elapsed=elapsed; this.pointers=pointers;
    }
    public static MotionEvent obtain(MotionEvent source) {
        return new MotionEvent(source.action, source.x, source.y, source.elapsed, source.pointers);
    }
    public int getPointerCount() { return pointers; }
    public void setAction(int value) { action = value; }
    public void recycle() { }
    public long getEventTime() { return elapsed; }
    public long getDownTime() { return 0; }
    public float getX() { return x; }
    public float getY() { return y; }
    public float getRawX() { return x; }
    public float getRawY() { return y; }
    public MotionEvent(int action) { this.action = action; }
    public int getActionMasked() { return action; }
}
