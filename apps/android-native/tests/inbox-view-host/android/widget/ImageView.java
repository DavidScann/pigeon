package android.widget;

import android.content.Context;
import android.view.View;

/** Host double: the adapter only creates it, sizes it and hands it to the features hook. */
public class ImageView extends View {
    public enum ScaleType { FIT_CENTER, CENTER_CROP }
    public ImageView(Context context) { super(context); }
    public void setScaleType(ScaleType value) {}
    private android.graphics.drawable.Drawable drawable;
    public void setImageDrawable(android.graphics.drawable.Drawable value) { drawable = value; }
    public void setImageBitmap(android.graphics.Bitmap value) {}
    public android.graphics.drawable.Drawable getDrawable() { return drawable; }
}
