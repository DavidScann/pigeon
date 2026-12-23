package android.widget;

import android.content.Context;
import android.graphics.drawable.Drawable;

/** Host double: the value and its listener, moved by a test as a finger or a key would. */
public class SeekBar extends ProgressBar {
    public interface OnSeekBarChangeListener {
        void onProgressChanged(SeekBar bar, int progress, boolean fromUser);
        void onStartTrackingTouch(SeekBar bar);
        void onStopTrackingTouch(SeekBar bar);
    }
    private int progress, max = 100;
    private OnSeekBarChangeListener listener;
    private Drawable track, thumb;

    public SeekBar(Context context) { super(context, null, 0); }
    public void setMax(int value) { max = value; }
    public int getMax() { return max; }
    public int getProgress() { return progress; }
    public void setProgress(int value) {
        if (value == progress) return;
        progress = value;
        if (listener != null) listener.onProgressChanged(this, value, false);
    }
    public void setOnSeekBarChangeListener(OnSeekBarChangeListener value) { listener = value; }
    public void setProgressDrawable(Drawable value) { track = value; }
    public Drawable getProgressDrawable() { return track; }
    public void setThumb(Drawable value) { thumb = value; }
    public void setSplitTrack(boolean value) {}

    /** A finger: down, along to {@code value}, and optionally up. */
    public void dragForTest(int value, boolean release) {
        listener.onStartTrackingTouch(this);
        progress = value;
        listener.onProgressChanged(this, value, true);
        if (release) listener.onStopTrackingTouch(this);
    }
    /** An arrow key or a screen reader's step. */
    public void stepForTest(int value) {
        progress = value;
        listener.onProgressChanged(this, value, true);
    }
}
