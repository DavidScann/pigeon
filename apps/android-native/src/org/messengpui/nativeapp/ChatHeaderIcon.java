package org.messengpui.nativeapp;

import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;
import android.view.View;
import android.widget.TextView;

/** Small vector actions keep space for names and photos at narrow widths.
 * The accessible button label and click handling belong to the TextView. */
final class ChatHeaderIcon extends Drawable {
    enum Icon { BACK, FIND, PHONE, VIDEO, MORE }
    private final Icon icon;
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path path = new Path();
    private final int color;
    private boolean pressed;

    static void apply(TextView button, Icon icon, int size) {
        button.setTooltipText(button.getContentDescription());
        button.setText("");
        button.setPadding(0,0,0,0);
        android.view.ViewGroup.LayoutParams params = button.getLayoutParams();
        if (params.width != size || params.height != size) {
            params.width = params.height = size;
            button.setLayoutParams(params);
        }
        Drawable previous = button.getBackground();
        if (previous instanceof ChatHeaderIcon && ((ChatHeaderIcon)previous).color == button.getCurrentTextColor()) return;
        button.setBackground(new ChatHeaderIcon(icon,button.getCurrentTextColor()));
    }

    private ChatHeaderIcon(Icon icon, int color) {
        this.icon = icon;
        this.color = color;
        paint.setColor(color);
        paint.setStrokeCap(Paint.Cap.ROUND);
        paint.setStrokeJoin(Paint.Join.ROUND);
        paint.setStrokeWidth(2.25f);
        if (icon == Icon.BACK) {
            path.moveTo(20,12); path.lineTo(4,12);
            path.moveTo(11,5); path.lineTo(4,12); path.lineTo(11,19);
            setAutoMirrored(true);
        } else if (icon == Icon.PHONE) {
            path.moveTo(7.1f,2.7f);
            path.quadTo(6.3f,1.6f,4.7f,2.6f);
            path.cubicTo(1.5f,4.6f,1.4f,8.9f,7.8f,15.6f);
            path.cubicTo(13.2f,21.3f,18.6f,23.3f,21.3f,19.3f);
            path.quadTo(22.4f,17.7f,20.8f,16.7f);
            path.lineTo(16.8f,14.2f);
            path.quadTo(16,13.7f,15.1f,14.5f);
            path.lineTo(13.4f,16);
            path.quadTo(9.8f,14.2f,7.6f,10.4f);
            path.lineTo(9.3f,8.7f);
            path.quadTo(10,7.9f,9.3f,6.7f);
            path.close();
        } else if (icon == Icon.VIDEO) {
            path.addRoundRect(1,5,16,19,3,3, Path.Direction.CW);
            path.moveTo(17.5f,9); path.lineTo(22.5f,6); path.lineTo(22.5f,18); path.lineTo(17.5f,15); path.close();
        }
    }

    @Override public boolean isStateful() { return true; }
    @Override protected boolean onStateChange(int[] states) {
        boolean active = false;
        for (int state : states) if (state == android.R.attr.state_pressed || state == android.R.attr.state_focused) active = true;
        if (active == pressed) return false;
        pressed = active;
        invalidateSelf();
        return true;
    }

    @Override public void draw(Canvas canvas) {
        Rect b = getBounds();
        int save = canvas.save();
        canvas.translate(b.exactCenterX(), b.exactCenterY());
        float scale = Math.min(b.width(),b.height())/48f;
        canvas.scale(scale,scale);
        paint.setStyle(Paint.Style.FILL);
        if (pressed) {
            int alpha = paint.getAlpha();
            paint.setAlpha(alpha/6);
            canvas.drawCircle(0,0,20,paint);
            paint.setAlpha(alpha);
        }
        if (icon == Icon.BACK && getLayoutDirection()==View.LAYOUT_DIRECTION_RTL) canvas.scale(-1,1);
        canvas.translate(-12,-12);
        if (icon == Icon.FIND) {
            paint.setStyle(Paint.Style.STROKE);
            canvas.drawCircle(10.3f,10.3f,6.9f,paint);
            canvas.drawLine(15.5f,15.5f,21,21,paint);
        } else if (icon == Icon.MORE) {
            for (int x=5; x<=19; x+=7) canvas.drawCircle(x,12,2.2f,paint);
        } else {
            if (icon==Icon.BACK) paint.setStyle(Paint.Style.STROKE);
            canvas.drawPath(path,paint);
        }
        canvas.restoreToCount(save);
    }

    @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); invalidateSelf(); }
    @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); invalidateSelf(); }
    @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
}
