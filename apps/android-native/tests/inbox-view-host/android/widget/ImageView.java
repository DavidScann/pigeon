package android.widget;

import android.content.Context;
import android.view.View;

/** Host double: the adapter only creates it, sizes it and hands it to the features hook. */
public class ImageView extends View {
    public enum ScaleType { CENTER_CROP }
    public ImageView(Context context) { super(context); }
    public void setScaleType(ScaleType value) {}
}
