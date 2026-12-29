package org.messengpui.nativeapp;

import android.content.ComponentCallbacks2;
import android.content.res.Configuration;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.Shader;
import android.graphics.drawable.Drawable;
import android.os.SystemClock;
import android.view.View;

/**
 * What lies behind a themed chat: the theme's background gradient and, once it has arrived, its picture,
 * as they are, with nothing laid over them, as in Messenger. A photo of the person's own is dimmed.
 *
 * <p>The picture is made once, at the screen's size, and drawing it makes nothing. It is given up on memory pressure.
 *
 * <p>The picture has the size of the whole window and lies in the middle of what is under the status bar, as in
 * Messenger. It stays there: the header and the message box cover its ends, whose colors go over into theirs.
 */
final class ThemeBackdrop extends Drawable implements ComponentCallbacks2 {
    /** Over a photo of the person's own, so that times and names read on whatever it shows. As on the desktop. */
    private static final int PHOTO_SHADE = 0x61000000;

    private final int[] stops;
    private final int plain;
    private final Paint paint = new Paint(Paint.FILTER_BITMAP_FLAG);
    private Shader gradient;
    private Bitmap picture;
    /** Where the picture begins in the window, and where the view it is drawn in does. */
    private int top;
    private final int[] place = new int[2];
    /** Asks for the picture again, once, after the app was in the background and gave it up. */
    private Runnable reload, again;
    /** When the picture was first drawn, 0 before that, or -1 once it is there in full. */
    private long since = -1;

    /** {@code plain} is the screen's own colour, for a theme with only a picture. */
    ThemeBackdrop(ThemeLook look, int plain) {
        this.plain = plain;
        stops = look.background;
    }

    /**
     * A screen-sized picture of this file over the theme's colours. Null when the file is not
     * a picture. A worker's work.
     */
    static Bitmap compose(ThemeLook look, int plain, byte[] file, int width, int height) {
        int[] background = look.background;
        BitmapFactory.Options options = new BitmapFactory.Options();
        options.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(file, 0, file.length, options);
        if (options.outWidth <= 0 || options.outHeight <= 0 || width <= 0 || height <= 0) return null;
        int sample = 1;
        while (options.outWidth / (sample * 2) >= width && options.outHeight / (sample * 2) >= height) sample *= 2;
        options.inJustDecodeBounds = false;
        options.inSampleSize = sample;
        Bitmap decoded = BitmapFactory.decodeByteArray(file, 0, file.length, options);
        if (decoded == null) return null;
        Bitmap screen = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(screen);
        Paint paint = new Paint(Paint.FILTER_BITMAP_FLAG);
        canvas.drawColor(background.length == 1 ? background[0] : plain);
        if (background.length > 1) {
            paint.setShader(new LinearGradient(0, 0, 0, height, background, null, Shader.TileMode.CLAMP));
            canvas.drawRect(0, 0, width, height, paint);
            paint.setShader(null);
        }
        float scale = Math.max(width / (float) decoded.getWidth(), height / (float) decoded.getHeight());
        int across = Math.round(decoded.getWidth() * scale), down = Math.round(decoded.getHeight() * scale);
        boolean photo = look.photo() != null;
        // A theme's picture hangs from the top; what a photo is of tends to be in its middle.
        int left = (width - across) / 2, from = photo ? (height - down) / 2 : 0;
        canvas.drawBitmap(decoded, null, new Rect(left, from, left + across, from + down), paint);
        if (photo) canvas.drawColor(PHOTO_SHADE);
        decoded.recycle();
        return screen;
    }

    /** Puts the composed picture up, this far down the window. */
    void show(Bitmap next, int top, Runnable load) {
        picture = next;
        this.top = top;
        reload = load;
        again = null;
        since = PageMotion.allowed() ? 0 : -1;
        invalidateSelf();
    }

    boolean showsPicture() { return picture != null; }

    @Override protected void onBoundsChange(Rect bounds) {
        gradient = stops.length < 2 ? null : new LinearGradient(0, bounds.top, 0, Math.max(bounds.top + 1,
                bounds.bottom), stops, null, Shader.TileMode.CLAMP);
    }

    @Override public void draw(Canvas canvas) {
        Rect bounds = getBounds();
        if (picture != null) {
            Callback view = getCallback();
            if (view instanceof View) ((View) view).getLocationInWindow(place);
            float there = there();
            // It comes up over the colors that held its place.
            if (there < 1) colors(canvas, bounds);
            paint.setAlpha(Math.round(255 * there));
            canvas.drawBitmap(picture, bounds.left, bounds.top + top - place[1], paint);
            paint.setAlpha(255);
            if (there < 1) invalidateSelf();
            return;
        }
        colors(canvas, bounds);
        if (again != null) {
            Runnable load = again;
            again = null;
            load.run();
        }
    }

    private void colors(Canvas canvas, Rect bounds) {
        paint.setShader(gradient);
        paint.setColor(stops.length > 0 ? stops[0] : plain);
        canvas.drawRect(bounds, paint);
        paint.setShader(null);
    }

    /** How much of the picture is there, from 0 to 1. */
    private float there() {
        if (since < 0) return 1;
        long now = SystemClock.uptimeMillis();
        if (since == 0) since = now;
        float part = (now - since) / (float) PageMotion.PAGE_MS;
        if (part >= 1) since = -1;
        return Math.min(1, part);
    }

    @Override public void onTrimMemory(int level) {
        // Hidden is not short of memory: the picture can be made again once this is drawn.
        Runnable later = level == TRIM_MEMORY_UI_HIDDEN && picture != null ? reload : null;
        picture = null;
        again = later;
        invalidateSelf();
    }

    @Override public void onLowMemory() {
        picture = null;
        again = null;
        invalidateSelf();
    }

    @Override public void onConfigurationChanged(Configuration configuration) {}
    @Override public void setAlpha(int alpha) {}
    @Override public void setColorFilter(ColorFilter filter) {}
    @Override public int getOpacity() { return PixelFormat.OPAQUE; }
}
