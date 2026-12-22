package org.messengpui.nativeapp;

import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.Rect;
import android.media.ExifInterface;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.util.Arrays;

/**
 * One picked picture made into a group photo: the centre square, upright, at most {@link #EDGE} wide, as
 * a new JPEG without the original's metadata. Call off the main thread.
 */
final class GroupPhoto {
    static final int EDGE = 1024;
    /** The most pixels decoded at once, whatever the picture's shape. */
    static final long MAX_PIXELS = 4L * 1024 * 1024;
    /** A side longer than this is refused unread. */
    static final int MAX_SIDE = 32768;

    private GroupPhoto() {}

    /** The decode subsampling, a power of two, or 0 for a picture that is not accepted. */
    static int sampleSize(int width, int height) {
        if (width <= 0 || height <= 0 || width > MAX_SIDE || height > MAX_SIDE) return 0;
        int sample = 1;
        while ((long) (width / sample) * (height / sample) > MAX_PIXELS
                || Math.min(width, height) / (sample * 2) >= EDGE) sample *= 2;
        return sample;
    }

    /** The centre square: left, top and side. */
    static int[] square(int width, int height) {
        int side = Math.min(width, height);
        return new int[]{ (width - side) / 2, (height - side) / 2, side };
    }

    /** The JPEG to upload, or null when the bytes are not a usable picture. */
    static byte[] prepare(byte[] raw) {
        BitmapFactory.Options options = new BitmapFactory.Options();
        options.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(raw, 0, raw.length, options);
        options.inSampleSize = sampleSize(options.outWidth, options.outHeight);
        if (options.inSampleSize == 0) return null;
        options.inJustDecodeBounds = false;
        Bitmap decoded = BitmapFactory.decodeByteArray(raw, 0, raw.length, options);
        if (decoded == null) return null;
        int[] crop = square(decoded.getWidth(), decoded.getHeight());
        if (crop[2] <= 0) return null;
        int edge = Math.min(EDGE, crop[2]);
        Bitmap out = Bitmap.createBitmap(edge, edge, Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(out);
        // JPEG has no transparency.
        canvas.drawColor(Color.WHITE);
        // The centre square stays the centre square however it is turned.
        Matrix turn = turn(orientation(raw), edge);
        canvas.concat(turn);
        canvas.drawBitmap(decoded, new Rect(crop[0], crop[1], crop[0] + crop[2], crop[1] + crop[2]),
                new Rect(0, 0, edge, edge), new Paint(Paint.FILTER_BITMAP_FLAG));
        decoded.recycle();
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        boolean written = out.compress(Bitmap.CompressFormat.JPEG, 90, bytes);
        out.recycle();
        byte[] made = bytes.toByteArray();
        if (written && made.length > 0 && made.length <= AttachmentInput.LIMIT) return made;
        Arrays.fill(made, (byte) 0);
        return null;
    }

    private static int orientation(byte[] raw) {
        try {
            return new ExifInterface(new ByteArrayInputStream(raw))
                    .getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL);
        } catch (IOException | RuntimeException unreadable) {
            return ExifInterface.ORIENTATION_NORMAL;
        }
    }

    /** What the stored orientation asks for, about the middle of a square of side {@code edge}. */
    private static Matrix turn(int orientation, int edge) {
        Matrix matrix = new Matrix();
        float middle = edge / 2f;
        switch (orientation) {
            case ExifInterface.ORIENTATION_FLIP_HORIZONTAL: matrix.setScale(-1, 1, middle, middle); break;
            case ExifInterface.ORIENTATION_ROTATE_180: matrix.setRotate(180, middle, middle); break;
            case ExifInterface.ORIENTATION_FLIP_VERTICAL: matrix.setScale(1, -1, middle, middle); break;
            case ExifInterface.ORIENTATION_TRANSPOSE:
                matrix.setRotate(90, middle, middle);
                matrix.postScale(-1, 1, middle, middle);
                break;
            case ExifInterface.ORIENTATION_ROTATE_90: matrix.setRotate(90, middle, middle); break;
            case ExifInterface.ORIENTATION_TRANSVERSE:
                matrix.setRotate(270, middle, middle);
                matrix.postScale(-1, 1, middle, middle);
                break;
            case ExifInterface.ORIENTATION_ROTATE_270: matrix.setRotate(270, middle, middle); break;
            default: break;
        }
        return matrix;
    }
}
