package org.messengpui.nativeapp;

import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.ColorSpace;
import android.graphics.Matrix;
import android.graphics.Paint;
import java.io.OutputStream;

/** Android's decoder and encoder for {@link LargePicture}. Reads the held file; writes no file. */
final class PictureCodec implements LargePicture.Codec {
    static final LargePicture.Codec ANDROID = new PictureCodec();

    private PictureCodec() {}

    @Override public int[] size(MediaData file) {
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeStream(file.stream(), null, bounds);
        return bounds.outWidth <= 0 || bounds.outHeight <= 0 ? null : new int[] {bounds.outWidth, bounds.outHeight};
    }

    @Override public LargePicture.Frame decode(MediaData file, int sample, int turn) {
        BitmapFactory.Options options = new BitmapFactory.Options();
        options.inSampleSize = sample;
        options.inPreferredConfig = Bitmap.Config.ARGB_8888;
        // The file that is made carries no colour profile.
        options.inPreferredColorSpace = ColorSpace.get(ColorSpace.Named.SRGB);
        Bitmap stored = BitmapFactory.decodeStream(file.stream(), null, options);
        if (stored == null) return null;
        if (turn <= 1 && !stored.hasAlpha()) return frame(stored);
        Bitmap drawn = null;
        try {
            int width = stored.getWidth(), height = stored.getHeight();
            boolean sideways = ViewerRegion.turned(turn);
            drawn = Bitmap.createBitmap(sideways ? height : width, sideways ? width : height,
                    Bitmap.Config.ARGB_8888);
            Canvas canvas = new Canvas(drawn);
            // A JPEG has nothing see-through.
            canvas.drawColor(Color.WHITE);
            Matrix upright = new Matrix();
            upright.setValues(PhotoEdit.upright(turn, width, height));
            canvas.drawBitmap(stored, upright, new Paint(Paint.FILTER_BITMAP_FLAG));
            return frame(drawn);
        } catch (RuntimeException | OutOfMemoryError failed) {
            if (drawn != null) drawn.recycle();
            throw failed;
        } finally {
            stored.recycle();
        }
    }

    private static LargePicture.Frame frame(Bitmap picture) {
        return new LargePicture.Frame() {
            @Override public int width() { return picture.getWidth(); }
            @Override public int height() { return picture.getHeight(); }
            @Override public boolean write(int quality, OutputStream out) {
                return picture.compress(Bitmap.CompressFormat.JPEG, quality, out);
            }
            @Override public void release() { picture.recycle(); }
        };
    }
}
