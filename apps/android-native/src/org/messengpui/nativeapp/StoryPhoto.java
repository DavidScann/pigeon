package org.messengpui.nativeapp;

import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.Shader;
import java.io.ByteArrayOutputStream;
import java.util.Arrays;

/** Pictures for stories. Call off the main thread. */
final class StoryPhoto {
    /** The page a story is, as Facebook's composer draws it. */
    static final int WIDTH = 1_080, HEIGHT = 1_920;
    /** The longest side of the small picture that goes with an answer. */
    static final int SMALL = 480;

    final byte[] jpeg;
    final Bitmap shown;

    private StoryPhoto(byte[] jpeg, Bitmap shown) {
        this.jpeg = jpeg;
        this.shown = shown;
    }

    /** Where a picture goes on the page: all of it, as large as fits, in the middle. Left, top, right, bottom. */
    static float[] place(int width, int height) {
        float scale = Math.min(WIDTH / (float) width, HEIGHT / (float) height);
        float wide = width * scale, high = height * scale;
        return new float[] {(WIDTH - wide) / 2, (HEIGHT - high) / 2, (WIDTH + wide) / 2, (HEIGHT + high) / 2};
    }

    /** The picked picture on a page of its own colors, without the original's metadata. Null when unreadable. */
    static StoryPhoto page(byte[] raw) {
        Bitmap picture = WebChatTools.sample(raw, 2 * HEIGHT - 1);
        if (picture == null) return null;
        Bitmap page = Bitmap.createBitmap(WIDTH, HEIGHT, Bitmap.Config.ARGB_8888);
        Bitmap ends = Bitmap.createScaledBitmap(picture, 1, 2, true);
        Canvas canvas = new Canvas(page);
        Paint ground = new Paint();
        ground.setShader(new LinearGradient(0, 0, 0, HEIGHT, ends.getPixel(0, 0) | 0xff000000,
                ends.getPixel(0, 1) | 0xff000000, Shader.TileMode.CLAMP));
        canvas.drawRect(0, 0, WIDTH, HEIGHT, ground);
        float[] at = place(picture.getWidth(), picture.getHeight());
        canvas.drawBitmap(picture, null, new RectF(at[0], at[1], at[2], at[3]), new Paint(Paint.FILTER_BITMAP_FLAG));
        byte[] made = jpeg(page, 90);
        return made == null ? null : new StoryPhoto(made, page);
    }

    /** A small copy of a story, to go with an answer to it, or null. */
    static StoryPhoto small(byte[] raw) {
        Bitmap picture = raw == null ? null : WebChatTools.sample(raw, SMALL);
        if (picture == null) return null;
        int largest = Math.max(picture.getWidth(), picture.getHeight());
        if (largest > SMALL) picture = Bitmap.createScaledBitmap(picture, Math.max(1, picture.getWidth() * SMALL / largest),
                Math.max(1, picture.getHeight() * SMALL / largest), true);
        byte[] made = jpeg(picture, 80);
        return made == null ? null : new StoryPhoto(made, picture);
    }

    private static byte[] jpeg(Bitmap picture, int quality) {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        boolean written = picture.compress(Bitmap.CompressFormat.JPEG, quality, bytes);
        byte[] made = bytes.toByteArray();
        if (written && made.length > 0 && made.length <= AttachmentInput.LIMIT) return made;
        Arrays.fill(made, (byte) 0);
        return null;
    }
}
