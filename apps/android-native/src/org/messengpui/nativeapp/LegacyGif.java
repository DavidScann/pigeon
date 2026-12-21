package org.messengpui.nativeapp;

import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Movie;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.drawable.Animatable;
import android.graphics.drawable.Drawable;
import android.os.SystemClock;

/** API 26–27 GIF viewer. Decode the bounded source on the attachment worker.
 * Only the one open viewer advances frames, on a software drawing surface. */
@SuppressWarnings("deprecation")
final class LegacyGif extends Drawable implements Animatable {
    private final Movie movie;
    private final Paint paint = new Paint(Paint.FILTER_BITMAP_FLAG);
    private final int duration;
    private final Runnable frame = this::invalidateSelf;
    private long started;
    private int position;
    private boolean playing;

    private LegacyGif(Movie movie) {
        this.movie = movie;
        duration = movie.duration();
    }

    static LegacyGif decode(byte[] bytes) {
        if (!GifTranscoder.supportedCanvas(bytes)) return null;
        Movie movie = Movie.decodeByteArray(bytes, 0, bytes.length);
        if (movie == null || movie.width() < 1 || movie.height() < 1
                || movie.width() > 4096 || movie.height() > 4096
                || (long)movie.width() * movie.height() > 4_194_304 || movie.duration() <= 0) return null;
        return new LegacyGif(movie);
    }

    static int frameTime(long elapsed, int duration) {
        return duration <= 0 ? 0 : (int)(Math.max(0L, elapsed) % duration);
    }

    @Override public int getIntrinsicWidth() { return movie.width(); }
    @Override public int getIntrinsicHeight() { return movie.height(); }
    @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); invalidateSelf(); }
    @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); invalidateSelf(); }

    @Override public void start() {
        if (playing) return;
        playing = true;
        started = SystemClock.uptimeMillis() - position;
        invalidateSelf();
    }

    @Override public void stop() {
        if (playing) position = frameTime(SystemClock.uptimeMillis() - started, duration);
        playing = false;
        unscheduleSelf(frame);
    }

    @Override public boolean isRunning() { return playing; }

    @Override public void draw(Canvas canvas) {
        Rect area = getBounds();
        if (area.isEmpty()) return;
        long now = SystemClock.uptimeMillis();
        if (playing) position = frameTime(now - started, duration);
        movie.setTime(position);
        int saved = canvas.save();
        canvas.translate(area.left, area.top);
        canvas.scale((float)area.width() / movie.width(), (float)area.height() / movie.height());
        movie.draw(canvas, 0, 0, paint);
        canvas.restoreToCount(saved);
        if (playing) {
            unscheduleSelf(frame);
            scheduleSelf(frame, now + 40);
        }
    }
}
