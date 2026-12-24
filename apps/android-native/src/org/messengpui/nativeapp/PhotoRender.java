package org.messengpui.nativeapp;

import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.ColorSpace;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PorterDuff;
import java.io.IOException;
import java.io.OutputStream;
import java.util.Arrays;
import java.util.List;

/**
 * Draws the steps of a {@link PhotoEdit}, for the picture on screen and for the one that is sent, with the
 * same code. Writes no file.
 *
 * <p>Memory: the decoded picture and the drawn one are each at most {@link PhotoEdit#MAX_PIXELS} pixels,
 * 48 MiB at four bytes a pixel, and only until the first is drawn into the second. What is encoded is held
 * to the attachment limit of 8 MiB.
 */
final class PhotoRender {
    /** A rendered photo. The bytes are the caller's to wipe. */
    static final class Made {
        final byte[] bytes;
        final String type;
        final int width, height;
        /** The picture was decoded smaller than it is, to keep within the bound. */
        final boolean scaled;

        Made(byte[] bytes, String type, int width, int height, boolean scaled) {
            this.bytes = bytes;
            this.type = type;
            this.width = width;
            this.height = height;
            this.scaled = scaled;
        }
    }

    private static final int[] QUALITIES = {92, 85, 75};

    private PhotoRender() {}

    /** The size of a picture file as it is shown, or null when it is no picture. */
    static int[] size(byte[] file) {
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(file, 0, file.length, bounds);
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0 || bounds.outWidth > 32768 || bounds.outHeight > 32768)
            return null;
        return ViewerRegion.turned(MediaCleaner.turn(file)) ? new int[] {bounds.outHeight, bounds.outWidth}
                : new int[] {bounds.outWidth, bounds.outHeight};
    }

    /**
     * The photo with its steps drawn on it, at its own size or the largest the bound allows, or null when no
     * form of it fits the attachment limit. A worker thread only.
     *
     * @throws OutOfMemoryError when the bitmaps cannot be had; nothing is made then
     */
    static Made render(byte[] file, String type, PhotoEdit edit) throws IOException {
        int[] size = size(file);
        if (size == null) throw new IOException("Not a picture");
        int first = PhotoEdit.sample(size[0], size[1], PhotoEdit.MAX_PIXELS);
        // A picture too large to send even at the lowest quality is halved, at most twice.
        for (int sample = first; sample <= first * 4; sample *= 2) {
            Made made = render(file, type, edit, sample, false);
            if (made != null) return made;
        }
        return null;
    }

    /** Only for a still the picker has identified. Edits, if any, are already in the pixels. */
    static Made standard(byte[] file, String type) throws IOException {
        int[] size = size(file);
        if (size == null || !type.equals(MediaCleaner.imageType(file)) || !PhotoEdit.editable(type, file))
            throw new IOException("Not a still photo");
        PhotoEdit whole = new PhotoEdit(size[0], size[1]);
        return render(file, type, whole, PhotoQuality.sample(size[0], size[1]), true);
    }

    private static Made render(byte[] file, String type, PhotoEdit edit, int sample, boolean standard) throws IOException {
        BitmapFactory.Options options = new BitmapFactory.Options();
        options.inSampleSize = sample;
        options.inPreferredConfig = Bitmap.Config.ARGB_8888;
        options.inPreferredColorSpace = ColorSpace.get(ColorSpace.Named.SRGB);
        Bitmap stored = BitmapFactory.decodeByteArray(file, 0, file.length, options);
        if (stored == null) throw new IOException("Not a picture");
        Bitmap drawn = null;
        try {
            int exif = MediaCleaner.turn(file);
            int storedWidth = stored.getWidth(), storedHeight = stored.getHeight();
            boolean sideways = ViewerRegion.turned(exif);
            int width = sideways ? storedHeight : storedWidth, height = sideways ? storedWidth : storedHeight;
            int[] out = standard ? PhotoQuality.fit(width, height) : edit.size(width, height);
            boolean clear = "image/png".equals(PhotoEdit.type(type, stored.hasAlpha()));
            drawn = Bitmap.createBitmap(out[0], out[1], Bitmap.Config.ARGB_8888);
            Canvas canvas = new Canvas(drawn);
            if (!clear) canvas.drawColor(Color.WHITE);
            paint(canvas, stored, PhotoEdit.upright(exif, storedWidth, storedHeight), width, height,
                    edit.matrix(width, height, out[0], out[1]), edit.steps(), null);
            stored.recycle();
            stored = null;
            byte[] bytes = null;
            String written = "image/png";
            if (clear) {
                bytes = encode(drawn, Bitmap.CompressFormat.PNG, 100);
                // Too large as it is: see-through parts go white and it is written as a photo.
                if (bytes == null) canvas.drawColor(Color.WHITE, PorterDuff.Mode.DST_OVER);
            }
            for (int i = 0; bytes == null && i < QUALITIES.length; i++) {
                written = "image/jpeg";
                bytes = encode(drawn, Bitmap.CompressFormat.JPEG, QUALITIES[i]);
            }
            return bytes == null ? null : new Made(bytes, written, out[0], out[1], standard || sample > 1);
        } finally {
            if (stored != null) stored.recycle();
            if (drawn != null) drawn.recycle();
        }
    }

    /**
     * Draws {@code picture} and the steps on it. {@code upright} takes the picture's pixels to an upright
     * picture of {@code width} by {@code height}; {@code seen} takes that to the canvas.
     *
     * @param pending a line being drawn or words being placed, on top of the steps, or null
     */
    static void paint(Canvas canvas, Bitmap picture, float[] upright, int width, int height, float[] seen,
            List<PhotoEdit.Step> steps, PhotoEdit.Step pending) {
        canvas.drawBitmap(picture, matrix(PhotoEdit.concat(seen, upright)), new Paint(Paint.FILTER_BITMAP_FLAG));
        canvas.save();
        canvas.concat(matrix(seen));
        Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.LINEAR_TEXT_FLAG | Paint.SUBPIXEL_TEXT_FLAG);
        for (PhotoEdit.Step step : steps) mark(canvas, paint, step, width, height);
        if (pending != null) mark(canvas, paint, pending, width, height);
        canvas.restore();
    }

    private static Matrix matrix(float[] values) {
        Matrix matrix = new Matrix();
        matrix.setValues(values);
        return matrix;
    }

    private static void mark(Canvas canvas, Paint paint, PhotoEdit.Step step, int width, int height) {
        int shorter = Math.min(width, height);
        if (step.kind == PhotoEdit.STROKE) {
            float wide = step.size * shorter;
            paint.setColor(step.color);
            if (step.points.length == 2) {
                paint.setStyle(Paint.Style.FILL);
                canvas.drawCircle(step.points[0] * width, step.points[1] * height, wide / 2, paint);
                return;
            }
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(wide);
            paint.setStrokeCap(Paint.Cap.ROUND);
            paint.setStrokeJoin(Paint.Join.ROUND);
            Path path = new Path();
            path.moveTo(step.points[0] * width, step.points[1] * height);
            for (int i = 2; i < step.points.length; i += 2)
                path.lineTo(step.points[i] * width, step.points[i + 1] * height);
            canvas.drawPath(path, paint);
        } else if (step.kind == PhotoEdit.TEXT) {
            String[] lines = step.text.split("\n");
            float high = step.size * shorter;
            paint.setTextSize(high);
            paint.setTextAlign(Paint.Align.CENTER);
            paint.setStrokeJoin(Paint.Join.ROUND);
            float widest = 0;
            for (String line : lines) widest = Math.max(widest, paint.measureText(line));
            // Words wider than the picture are made to fit it.
            if (widest > 0.95f * shorter) high *= 0.95f * shorter / widest;
            paint.setTextSize(high);
            canvas.save();
            canvas.translate(step.x * width, step.y * height);
            canvas.rotate(-90 * step.turns);
            // A dark edge around light words and a light one around dark words keep them legible on any photo.
            int edge = Color.luminance(step.color) > 0.3f ? 0xcc000000 : 0xccffffff;
            float line = high * 1.2f, baseline = -(lines.length - 1) * line / 2 + high * 0.35f;
            for (String words : lines) {
                paint.setStyle(Paint.Style.STROKE);
                paint.setStrokeWidth(high * 0.12f);
                paint.setColor(edge);
                canvas.drawText(words, 0, baseline, paint);
                paint.setStyle(Paint.Style.FILL);
                paint.setColor(step.color);
                canvas.drawText(words, 0, baseline, paint);
                baseline += line;
            }
            canvas.restore();
        }
    }

    /** The encoded picture, or null when it is over the attachment limit. */
    private static byte[] encode(Bitmap picture, Bitmap.CompressFormat format, int quality) {
        Bounded out = new Bounded();
        try {
            return picture.compress(format, quality, out) ? out.bytes() : null;
        } finally {
            out.wipe();
        }
    }

    /** Holds up to the attachment limit, and notes when more was offered. */
    private static final class Bounded extends OutputStream {
        private byte[] held = new byte[256 * 1024];
        private int size;
        private boolean over;

        @Override public void write(int value) { write(new byte[] {(byte) value}, 0, 1); }

        @Override public void write(byte[] from, int offset, int length) {
            if (over || length > AttachmentInput.LIMIT - size) {
                over = true;
                return;
            }
            if (size + length > held.length) {
                byte[] old = held;
                held = Arrays.copyOf(old, Math.min(AttachmentInput.LIMIT, Math.max(size + length, old.length * 2)));
                Arrays.fill(old, (byte) 0);
            }
            System.arraycopy(from, offset, held, size, length);
            size += length;
        }

        byte[] bytes() { return over || size == 0 ? null : Arrays.copyOf(held, size); }

        void wipe() { Arrays.fill(held, (byte) 0); }
    }
}
