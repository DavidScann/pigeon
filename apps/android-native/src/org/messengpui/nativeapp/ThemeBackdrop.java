package org.messengpui.nativeapp;

import android.content.ComponentCallbacks2;
import android.content.res.Configuration;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.ColorFilter;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.Shader;
import android.graphics.drawable.Drawable;

/**
 * What lies behind a themed chat: the theme's background gradient and, once it has arrived, its picture,
 * at full strength; a thin veil only where the words on them would not be seen ({@link ThemeLook}).
 *
 * <p>The picture is made once, at the screen's size, with the veil already in it, and drawing it makes
 * nothing. It is given up on memory pressure.
 *
 * <p>Implementation choice: the picture stays where the screen is, fills it, and is cut at the sides or the
 * bottom.
 */
final class ThemeBackdrop extends Drawable implements ComponentCallbacks2 {
    /** How large a block of the picture is judged as one colour when the veil is chosen. */
    private static final int BLOCK = 8;

    private final int[] stops;
    private final int plain;
    private final Paint paint = new Paint(Paint.FILTER_BITMAP_FLAG);
    private Shader gradient;
    private Bitmap picture;
    /** Asks for the picture again, once, after the app was in the background and gave it up. */
    private Runnable reload, again;

    /** {@code plain} is the screen's own colour, for a theme with only a picture. */
    ThemeBackdrop(ThemeLook look, int plain) {
        this.plain = plain;
        stops = veiled(look.groundInk, look.background);
    }

    /** The gradient's stops as seen through the veil that they need. */
    static int[] veiled(int ink, int[] background) {
        if (background.length == 0) return new int[0];
        int[] least = { 255, 255, 255 }, most = { 0, 0, 0 };
        for (int stop : background) {
            for (int c = 0; c < 3; c++) {
                int channel = stop >> (16 - 8 * c) & 0xff;
                least[c] = Math.min(least[c], channel);
                most[c] = Math.max(most[c], channel);
            }
        }
        int veil = ThemeLook.veil(ink, Color.rgb(least[0], least[1], least[2]),
                Color.rgb(most[0], most[1], most[2]));
        int[] seen = new int[background.length];
        for (int i = 0; i < seen.length; i++) seen[i] = ThemeLook.over(ThemeLook.veilOf(ink), background[i], veil);
        return seen;
    }

    /**
     * A screen-sized picture of this file over the theme's colours, under the veil it needs. Null when the
     * file is not a picture. A worker's work.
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
        int left = (width - across) / 2;
        canvas.drawBitmap(decoded, null, new Rect(left, 0, left + across, down), paint);
        decoded.recycle();
        int[] pixels = new int[width * height];
        screen.getPixels(pixels, 0, width, 0, 0, width, height);
        int[] found = ThemeLook.extremes(pixels, width, height, BLOCK);
        int veil = ThemeLook.veil(look.groundInk, found[0], found[1]);
        if (veil > 0) canvas.drawColor(ThemeLook.veilOf(look.groundInk) & 0xffffff | veil << 24);
        return screen;
    }

    /** Puts the composed picture up. */
    void show(Bitmap next, Runnable load) {
        picture = next;
        reload = load;
        again = null;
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
            canvas.drawBitmap(picture, bounds.left, bounds.top, paint);
            return;
        }
        paint.setShader(gradient);
        paint.setColor(stops.length > 0 ? stops[0] : plain);
        canvas.drawRect(bounds, paint);
        paint.setShader(null);
        if (again != null) {
            Runnable load = again;
            again = null;
            load.run();
        }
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
