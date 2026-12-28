package org.messengpui.nativeapp;

import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Color;
import android.media.ExifInterface;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;

/**
 * One picked photo made into a chat's background: upright and whole, no larger than a screen needs, as a new JPEG
 * without the original's metadata. Call off the main thread.
 */
final class ChatPhoto {
    /** The longer side, and the most pixels that are decoded for it. */
    static final int EDGE = 2560;
    private static final long MOST_PIXELS = 16L * 1024 * 1024;

    /** The photo from its beginning, each time it is asked. */
    interface Source { InputStream open() throws IOException; }

    private ChatPhoto() {}

    /** The JPEG to keep, or null when this is not a usable picture. */
    static byte[] prepare(Source source) {
        try {
            BitmapFactory.Options options = new BitmapFactory.Options();
            options.inJustDecodeBounds = true;
            try (InputStream in = source.open()) { BitmapFactory.decodeStream(in, null, options); }
            options.inSampleSize = sample(options.outWidth, options.outHeight);
            if (options.inSampleSize == 0) return null;
            options.inJustDecodeBounds = false;
            Bitmap decoded;
            try (InputStream in = source.open()) { decoded = BitmapFactory.decodeStream(in, null, options); }
            if (decoded == null) return null;
            int turn = ExifInterface.ORIENTATION_NORMAL;
            try (InputStream in = source.open()) {
                turn = new ExifInterface(in).getAttributeInt(ExifInterface.TAG_ORIENTATION, turn);
            } catch (IOException | RuntimeException unreadable) { /* It stays as it is. */ }
            android.graphics.Matrix matrix = GroupPhoto.turn(turn, 0);
            float scale = Math.min(1, EDGE / (float) Math.max(decoded.getWidth(), decoded.getHeight()));
            matrix.postScale(scale, scale);
            Bitmap upright = Bitmap.createBitmap(decoded, 0, 0, decoded.getWidth(), decoded.getHeight(), matrix, true);
            if (upright.hasAlpha()) {
                // JPEG has no transparency.
                Bitmap flat = Bitmap.createBitmap(upright.getWidth(), upright.getHeight(), Bitmap.Config.ARGB_8888);
                Canvas canvas = new Canvas(flat);
                canvas.drawColor(Color.WHITE);
                canvas.drawBitmap(upright, 0, 0, null);
                upright = flat;
            }
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            return upright.compress(Bitmap.CompressFormat.JPEG, 88, out) ? out.toByteArray() : null;
        } catch (IOException | RuntimeException | OutOfMemoryError unreadable) { return null; }
    }

    /** The decode subsampling, a power of two, or 0 for no picture. */
    static int sample(int width, int height) {
        if (width <= 0 || height <= 0 || width > GroupPhoto.MAX_SIDE || height > GroupPhoto.MAX_SIDE) return 0;
        int sample = 1;
        while (Math.max(width, height) / (sample * 2) >= EDGE
                || (long) (width / sample) * (height / sample) > MOST_PIXELS) sample *= 2;
        return sample;
    }
}
